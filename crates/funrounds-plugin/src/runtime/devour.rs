// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{EngineAction, Runtime, spatial_transfer};
use crate::{
    capability::{Probe, imports},
    damage::{InternalDamageContext, NativeDamageCall, apply_native_damage, reflection_available, with_internal_damage_context},
    effects::{
        BodyRender, CameraPlacement, ThirdPerson, body_render_probe, carried_renderables, disguise_camera_probe, ghost_visibility_probe,
        transmit::{TransmitLease, TransmitPair},
    },
    fault::{Fault, Mechanism},
    game::{DamagePlayers, LivePlayer, live_entity_pointer},
    identification::teammates_are_enemies,
    imomoe_native_base as native,
    projectiles::forward,
    s2sdk::{self, ListenOverride, MoveType},
};
use funrounds_core::{
    Phase, PlayerTask, RingLanding,
    v2::{DevourSettings, DevourTrigger},
};
use plugify::{Str, Vec3};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
};

const DEVOUR_CONE_MIN_DOT: f32 = 0.5735;
const FOLLOW_CAMERA_DISTANCE: f32 = 120.0;
const FOLLOW_CAMERA_HEIGHT: f32 = 64.0;
const MAX_CARRIER_SCALE: f32 = 1.8;
const FALLBACK_SKY_OFFSETS: [f32; 4] = [4096.0, 2048.0, 1024.0, 512.0];
const MAX_COORD_BOUND: f32 = 16_000.0;
const DEATH_WEAPON: &str = "knife";
// Eye pitch is not the Pawn's body orientation. Leave angles untouched on teleport.
const UNCHANGED_ANGLES: Vec3 = Vec3 {
    x: f32::NAN,
    y: f32::NAN,
    z: f32::NAN,
};

type DigestAuthorization = Option<(i32, i32)>;
thread_local! {
    static DIGEST_FINISHING: Cell<DigestAuthorization> = const { Cell::new(None) };
}

pub(crate) fn is_authorized_digest_damage(victim_pawn: i32, attacker_pawn: i32) -> bool {
    DIGEST_FINISHING.get() == Some((victim_pawn, attacker_pawn))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DigestAction {
    pub devourer: PlayerTask,
    pub victim: PlayerTask,
    pub weapon: i32,
    pub heal_on_kill: i32,
    pub heal_cap_hp: i32,
    pub fallback_origin_bits: [u32; 3],
    pub saved_move_type: MoveType,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Capture { devourer: PlayerTask, victim: PlayerTask },
    Digest(DigestAction),
}

struct VictimSession {
    devourer: PlayerTask,
    victim: PlayerTask,
    settings: DevourSettings,
    digest_at: f32,
    saved_origin: Vec3,
    saved_move_type: MoveType,
    body: Option<BodyRender>,
    camera: ThirdPerson,
    leases_claimed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OwnedOverride {
    receiver_steamid: u64,
    sender_steamid: u64,
    prior: ListenOverride,
    applied: ListenOverride,
}

#[derive(Default)]
struct BellyComms {
    owned_voice: BTreeMap<(i32, i32), OwnedOverride>,
    owned_chat: BTreeMap<(i32, i32), OwnedOverride>,
    last_humans: Vec<(i32, u64)>,
}

impl BellyComms {
    fn imports_available() -> bool {
        unsafe {
            std::ptr::addr_of!(s2sdk::__s2sdk_GetClientListening).read().is_some()
                && std::ptr::addr_of!(s2sdk::__s2sdk_SetClientListening).read().is_some()
                && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientChatListening).read().is_some()
                && std::ptr::addr_of!(s2sdk::__s2sdk_SetClientChatListening).read().is_some()
                && std::ptr::addr_of!(s2sdk::__s2sdk_GetClientSteamID64).read().is_some()
                && std::ptr::addr_of!(s2sdk::__s2sdk_IsClientInGame).read().is_some()
                && std::ptr::addr_of!(s2sdk::__s2sdk_IsFakeClient).read().is_some()
                && std::ptr::addr_of!(s2sdk::__s2sdk_GetMaxClients).read().is_some()
        }
    }

    fn human_steamid(slot: i32) -> Option<u64> {
        if !s2sdk::IsClientInGame(slot) || s2sdk::IsFakeClient(slot) {
            return None;
        }
        let id = s2sdk::GetClientSteamID64(slot);
        (id != 0).then_some(id)
    }

    fn current_humans() -> Option<Vec<(i32, u64)>> {
        if !Self::imports_available() {
            return None;
        }
        Some(
            (0..s2sdk::GetMaxClients())
                .filter_map(|slot| Self::human_steamid(slot).map(|id| (slot, id)))
                .collect(),
        )
    }

    fn sync_channel(
        owned: &mut BTreeMap<(i32, i32), OwnedOverride>,
        desired: BTreeMap<(i32, i32), ListenOverride>,
        human_ids: &HashMap<i32, u64>,
        preserve_prior_mute_on_hear: bool,
        get: fn(i32, i32) -> ListenOverride,
        set: fn(i32, i32, ListenOverride),
    ) {
        let stale = owned
            .iter()
            .filter_map(|(&pair, rec)| {
                let same_identities = human_ids.get(&pair.0) == Some(&rec.receiver_steamid) && human_ids.get(&pair.1) == Some(&rec.sender_steamid);
                (!same_identities || !desired.contains_key(&pair)).then_some(pair)
            })
            .collect::<Vec<_>>();
        for pair in stale {
            if let Some(rec) = owned.remove(&pair)
                && human_ids.get(&pair.0) == Some(&rec.receiver_steamid)
                && human_ids.get(&pair.1) == Some(&rec.sender_steamid)
                && get(pair.0, pair.1) == rec.applied
            {
                set(pair.0, pair.1, rec.prior);
            }
        }

        for (pair, target) in desired {
            let (Some(&receiver_steamid), Some(&sender_steamid)) = (human_ids.get(&pair.0), human_ids.get(&pair.1)) else {
                continue;
            };
            if let Some(&rec) = owned.get(&pair) {
                if rec.receiver_steamid == receiver_steamid && rec.sender_steamid == sender_steamid {
                    let current = get(pair.0, pair.1);
                    if current != rec.applied {
                        owned.remove(&pair);
                    } else {
                        let effective = if preserve_prior_mute_on_hear && target == ListenOverride::Hear && rec.prior == ListenOverride::Mute {
                            ListenOverride::Mute
                        } else {
                            target
                        };
                        if effective == rec.prior {
                            owned.remove(&pair);
                            set(pair.0, pair.1, rec.prior);
                        } else {
                            if current != effective {
                                set(pair.0, pair.1, effective);
                            }
                            if let Some(entry) = owned.get_mut(&pair) {
                                entry.applied = effective;
                            }
                        }
                        continue;
                    }
                } else {
                    owned.remove(&pair);
                }
            }

            let current = get(pair.0, pair.1);
            let effective = if preserve_prior_mute_on_hear && target == ListenOverride::Hear && current == ListenOverride::Mute {
                ListenOverride::Mute
            } else {
                target
            };
            if current != effective {
                set(pair.0, pair.1, effective);
                owned.insert(
                    pair,
                    OwnedOverride {
                        receiver_steamid,
                        sender_steamid,
                        prior: current,
                        applied: effective,
                    },
                );
            }
        }
    }

    fn sync(&mut self, groups: &[(i32, Vec<i32>)]) {
        if groups.is_empty() && self.owned_voice.is_empty() && self.owned_chat.is_empty() {
            self.last_humans.clear();
            return;
        }
        let Some(humans) = Self::current_humans() else {
            self.owned_voice.clear();
            self.owned_chat.clear();
            self.last_humans.clear();
            return;
        };
        let human_ids: HashMap<i32, u64> = humans.iter().copied().collect();
        let mut desired_voice: BTreeMap<(i32, i32), ListenOverride> = BTreeMap::new();
        let mut desired_chat: BTreeMap<(i32, i32), ListenOverride> = BTreeMap::new();

        for (devourer, victims) in groups {
            let group = std::iter::once(*devourer).chain(victims.iter().copied()).collect::<BTreeSet<_>>();
            for &victim in victims {
                if !human_ids.contains_key(&victim) {
                    continue;
                }
                for &peer in &group {
                    if peer != victim && human_ids.contains_key(&peer) {
                        desired_voice.entry((victim, peer)).or_insert(ListenOverride::Hear);
                        desired_voice.entry((peer, victim)).or_insert(ListenOverride::Hear);
                    }
                }
                for &(outsider, _) in &humans {
                    if !group.contains(&outsider) {
                        desired_voice.insert((victim, outsider), ListenOverride::Mute);
                        desired_voice.insert((outsider, victim), ListenOverride::Mute);
                        desired_chat.insert((victim, outsider), ListenOverride::Mute);
                        desired_chat.insert((outsider, victim), ListenOverride::Mute);
                    }
                }
            }
        }

        Self::sync_channel(
            &mut self.owned_voice,
            desired_voice,
            &human_ids,
            true,
            s2sdk::GetClientListening,
            s2sdk::SetClientListening,
        );
        Self::sync_channel(
            &mut self.owned_chat,
            desired_chat,
            &human_ids,
            false,
            s2sdk::GetClientChatListening,
            s2sdk::SetClientChatListening,
        );
        self.last_humans = if groups.is_empty() { Vec::new() } else { humans };
    }

    fn clear(&mut self) {
        self.sync(&[]);
        self.owned_voice.clear();
        self.owned_chat.clear();
        self.last_humans.clear();
    }

    fn is_clean(&self) -> bool {
        self.owned_voice.is_empty() && self.owned_chat.is_empty()
    }
}

#[derive(Default)]
pub(crate) struct State {
    sessions: BTreeMap<i32, VictimSession>,
    cooldowns: HashMap<u32, f32>,
    re_devour_immunity: HashMap<u32, f32>,
    use_held: HashSet<i32>,
    last_devourer_origin: HashMap<i32, Vec3>,
    transmit: TransmitLease,
    comms: BellyComms,
}

impl State {
    pub(crate) fn is_victim_slot(&self, slot: i32) -> bool {
        self.sessions.contains_key(&slot)
    }

    pub(crate) fn is_victim_pawn(&self, pawn: i32) -> bool {
        pawn != -1 && self.sessions.values().any(|s| s.victim.player.pawn_handle == pawn as u32)
    }

    pub(crate) fn victim_protected(&self, victim_pawn: i32, attacker_pawn: i32) -> bool {
        self.is_victim_pawn(victim_pawn) && !is_authorized_digest_damage(victim_pawn, attacker_pawn)
    }

    pub(crate) fn swallowed_ghost_targets(&self) -> Vec<(i32, i32)> {
        self.sessions
            .iter()
            .filter_map(|(&slot, session)| {
                let pawn = session.victim.player.pawn_handle as i32;
                (pawn != -1).then_some((slot, pawn))
            })
            .collect()
    }

    pub(crate) fn belly_chat_recipients(&self, slot: i32) -> Option<(String, Vec<i32>)> {
        let session = self.sessions.get(&slot)?;
        if !session.settings.isolate_comms {
            return None;
        }
        let sender_name = s2sdk::GetClientName(slot).to_string();
        let devourer = session.devourer;
        let mut recipients = Vec::with_capacity(1 + self.sessions.len());
        recipients.push(devourer.player.slot);
        for (&victim_slot, other) in &self.sessions {
            if other.devourer == devourer && !recipients.contains(&victim_slot) {
                recipients.push(victim_slot);
            }
        }
        Some((sender_name, recipients))
    }

    pub(super) fn hud(&self, task: PlayerTask, now: f32, snapshot: &mut super::hud::HudSnapshot) {
        if let Some(session) = self.sessions.get(&task.player.slot).filter(|s| s.victim == task) {
            snapshot.until("hud.devour.swallowed", Some(session.digest_at), now);
            return;
        }
        let mut count = 0usize;
        let mut soonest = f32::INFINITY;
        for session in self.sessions.values() {
            if session.devourer == task {
                count += 1;
                soonest = soonest.min(session.digest_at);
            }
        }
        if count > 0 {
            snapshot.devour_holding(count, (soonest - now).max(0.0));
        }
    }

    fn held_count(&self, devourer: PlayerTask) -> usize {
        self.sessions.values().filter(|s| s.devourer == devourer).count()
    }

    fn holds_any(&self, player: PlayerTask) -> bool {
        self.sessions.values().any(|s| s.devourer == player)
    }

    fn sync_transmit(&mut self) -> Result<(), Fault> {
        if self.sessions.is_empty() {
            return self.transmit.clear().map_err(|error| Fault::mechanism(Mechanism::Devour, error));
        }
        let max_clients = s2sdk::GetMaxClients();
        let mut pairs = Vec::new();
        for (&victim_slot, session) in &self.sessions {
            let victim_pawn = session.victim.player.pawn_handle as i32;
            let mut hidden_entities = vec![victim_pawn];
            if let Some(player) = LivePlayer::resolve(victim_slot).filter(|p| p.pawn_handle == victim_pawn) {
                hidden_entities.extend(carried_renderables(player));
            }
            for recipient in 0..max_clients {
                if recipient != victim_slot && s2sdk::IsClientInGame(recipient) {
                    for &entity in &hidden_entities {
                        pairs.push(TransmitPair::new(recipient, entity));
                    }
                }
            }
        }
        self.transmit.sync(pairs).map_err(|error| Fault::mechanism(Mechanism::Devour, error))
    }

    fn sync_comms(&mut self) {
        let mut by_devourer: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
        for (&victim_slot, session) in &self.sessions {
            if session.settings.isolate_comms {
                by_devourer.entry(session.devourer.player.slot).or_default().push(victim_slot);
            }
        }
        let groups = by_devourer.into_iter().collect::<Vec<_>>();
        self.comms.sync(&groups);
    }

    fn clamp_last_enemy_deadlines(&mut self, devourer: PlayerTask, ffa: bool, now: f32) {
        let Some(devourer_team) = s2sdk::IsClientInGame(devourer.player.slot).then(|| s2sdk::GetClientTeam(devourer.player.slot) as i32) else {
            return;
        };
        let free_enemies_exist = (0..s2sdk::GetMaxClients()).any(|slot| {
            if slot == devourer.player.slot || self.sessions.contains_key(&slot) {
                return false;
            }
            let Some(live) = LivePlayer::resolve(slot) else { return false };
            let _ = live;
            teams_hostile(devourer_team, s2sdk::GetClientTeam(slot) as i32, ffa)
        });
        if free_enemies_exist {
            return;
        }
        for session in self.sessions.values_mut() {
            if session.devourer == devourer {
                session.digest_at = session.digest_at.min(now + session.settings.last_enemy_max_seconds);
            }
        }
    }

    pub(crate) fn discard_map_state(&mut self) {
        self.sessions.clear();
        self.cooldowns.clear();
        self.re_devour_immunity.clear();
        self.use_held.clear();
        self.last_devourer_origin.clear();
        self.transmit = TransmitLease::default();
        self.comms.clear();
    }

    pub(crate) fn is_clean(&self) -> bool {
        self.sessions.is_empty() && self.transmit.is_empty() && self.comms.is_clean()
    }

    fn release_use_buttons(&mut self) {
        if self.use_held.is_empty() {
            return;
        }
        // The native target selector is not called on every released-input frame.
        // Button state 0 is current down state; poll release so E cannot get stuck latched.
        self.use_held
            .retain(|&slot| LivePlayer::resolve(slot).is_some() && s2sdk::GetClientButtons(slot, 0) & (1 << 5) != 0);
    }
}

pub(super) fn probe() -> Probe {
    let mut probe = spatial_transfer::probe();
    probe.include(disguise_camera_probe());
    probe.include(body_render_probe());
    probe.include(ghost_visibility_probe());
    probe.include(crate::effects::weapon_rules::attack_hold_probe());
    imports!(probe;
        __s2sdk_GetClientListening, __s2sdk_SetClientListening,
        __s2sdk_GetClientChatListening, __s2sdk_SetClientChatListening,
        __s2sdk_GetClientSteamID64, __s2sdk_IsClientInGame, __s2sdk_IsFakeClient,
        __s2sdk_GetClientName, __s2sdk_GetClientHealth, __s2sdk_SetClientHealth,
        __s2sdk_GetClientWeapons, __s2sdk_GetEntityClassname,
        __s2sdk_TeleportEntity, __s2sdk_GetEntityMoveType, __s2sdk_SetEntityMoveType,
        __s2sdk_SetEntityAbsVelocity, __s2sdk_GetClientTeam, __s2sdk_GetClientButtons,
        __s2sdk_GetGameTickCount,
    );
    probe.require(reflection_available(), "import:TakeEntityDamageWithWeapon");
    probe.require(
        unsafe {
            std::ptr::addr_of!(native::__imomoe_native_base_SetPlayerFootstepsSuppressed)
                .read()
                .is_some()
        },
        "import:SetPlayerFootstepsSuppressed",
    );
    probe.require(
        unsafe {
            std::ptr::addr_of!(native::__imomoe_native_base_HasCurrentDirectKnifeContact)
                .read()
                .is_some()
        },
        "import:HasCurrentDirectKnifeContact",
    );
    probe.require(
        unsafe { std::ptr::addr_of!(native::__imomoe_native_base_SetTargetAttackCallback).read().is_some() },
        "import:SetTargetAttackCallback",
    );
    probe.require(
        unsafe {
            std::ptr::addr_of!(native::__imomoe_native_base_HasTargetAttackSupport)
                .read()
                .is_some_and(|f| f())
        },
        "native:RunPlayerCommand attack input",
    );
    probe.require(
        unsafe {
            std::ptr::addr_of!(native::__imomoe_native_base_HasUseTargetSupport).read().is_some()
                && std::ptr::addr_of!(native::__imomoe_native_base_HookUseTarget).read().is_some()
                && std::ptr::addr_of!(native::__imomoe_native_base_UnhookUseTarget).read().is_some()
        },
        "import:UseTargetHook",
    );
    probe.require(
        unsafe { std::ptr::addr_of!(native::__imomoe_native_base_HookPlayerCanAcquire).read().is_some() },
        "import:HookPlayerCanAcquire",
    );
    probe
}

fn teams_hostile(a: i32, b: i32, ffa: bool) -> bool {
    matches!(a, 2 | 3) && matches!(b, 2 | 3) && (ffa || a != b)
}

fn carrying_c4(slot: i32) -> bool {
    s2sdk::GetClientWeapons(slot)
        .iter()
        .any(|&weapon| s2sdk::IsValidEntHandle(weapon) && s2sdk::GetEntityClassname(weapon).as_str() == "weapon_c4")
}

fn carrying_hostage(pawn: i32) -> bool {
    let pawn_class = Str::from_str("CCSPlayerPawn");
    let services_field = Str::from_str("m_pHostageServices");
    let hostage_class = Str::from_str("CCSPlayer_HostageServices");
    let carried_field = Str::from_str("m_hCarriedHostage");
    if s2sdk::GetSchemaOffset(&pawn_class, &services_field) < 0 || s2sdk::GetSchemaOffset(&hostage_class, &carried_field) < 0 {
        return false;
    }
    let Some(ptr) = live_entity_pointer(pawn) else { return false };
    let services = s2sdk::GetEntSchema2(ptr, &pawn_class, &services_field, 0) as usize;
    if services == 0 {
        return false;
    }
    s2sdk::IsValidEntHandle(s2sdk::GetEntSchemaEnt2(services, &hostage_class, &carried_field, 0))
}

fn vec_sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
    }
}

fn vec_dot(a: Vec3, b: Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn vec_len_sq(v: Vec3) -> f32 {
    v.x * v.x + v.y * v.y + v.z * v.z
}

fn choose_isolated_destination(
    victim: LivePlayer,
    saved_origin: Vec3,
    devourer_origin: Vec3,
    settings: &DevourSettings,
    map_name: &str,
    existing_count: usize,
) -> Option<Vec3> {
    let map_key = map_name.to_ascii_lowercase();
    if let Some(layout) = settings.map_layouts.get(&map_key)
        && !layout.isolated_points.is_empty()
    {
        let idx = existing_count % layout.isolated_points.len();
        let point = layout.isolated_points[idx];
        let base = Vec3::from(point.origin);
        let spread = (existing_count / layout.isolated_points.len()) as f32;
        let offset_angle = spread * 2.1;
        let radius = if spread > 0.0 { (spread * 40.0).min(80.0) } else { 0.0 };
        let origin = Vec3 {
            x: base.x + offset_angle.cos() * radius,
            y: base.y + offset_angle.sin() * radius,
            z: base.z,
        };
        return Some(origin);
    }

    for anchor in [saved_origin, devourer_origin] {
        for dz in FALLBACK_SKY_OFFSETS {
            let candidate = Vec3 {
                x: anchor.x.clamp(-MAX_COORD_BOUND, MAX_COORD_BOUND),
                y: anchor.y.clamp(-MAX_COORD_BOUND, MAX_COORD_BOUND),
                z: (anchor.z + dz).clamp(-MAX_COORD_BOUND, MAX_COORD_BOUND),
            };
            if spatial_transfer::historical_destination_clear(victim, candidate) == Ok(true) {
                return Some(candidate);
            }
        }
    }
    None
}

fn choose_ejection_destination(
    victim: LivePlayer,
    devourer: Option<LivePlayer>,
    anchor_origin: Vec3,
    saved_origin: Vec3,
    settings: &DevourSettings,
    map_name: &str,
    phase: f32,
) -> Vec3 {
    if let Some(devourer_live) = devourer
        && let Some(landing) = spatial_transfer::ring_landing(
            victim,
            devourer_live,
            anchor_origin,
            RingLanding {
                radius_units: [44.0, 96.0],
                floor_probe_units: 96.0,
                candidate_count: 16,
            },
            phase,
        )
    {
        return landing;
    }
    if spatial_transfer::historical_destination_clear(victim, anchor_origin) == Ok(true) {
        return anchor_origin;
    }
    if let Some(layout) = settings.map_layouts.get(&map_name.to_ascii_lowercase()) {
        for point in &layout.return_points {
            let candidate = Vec3::from(point.origin);
            if spatial_transfer::historical_destination_clear(victim, candidate) == Ok(true) {
                return candidate;
            }
        }
    }
    saved_origin
}

fn find_use_target(runtime: &Runtime, devourer: LivePlayer, settings: &DevourSettings, ffa: bool) -> Option<LivePlayer> {
    let eye_pos = s2sdk::GetClientEyePosition(devourer.slot);
    let view_fwd = forward(s2sdk::GetClientEyeAngles(devourer.slot));
    let range_sq = settings.range_units * settings.range_units;
    let devourer_team = s2sdk::GetClientTeam(devourer.slot) as i32;
    let max_clients = s2sdk::GetMaxClients();
    let mut best: Option<(f32, LivePlayer)> = None;

    for slot in 0..max_clients {
        if slot == devourer.slot {
            continue;
        }
        let Some(candidate) = LivePlayer::resolve(slot) else { continue };
        let Some(candidate_task) = runtime.combat_task(candidate) else {
            continue;
        };
        if !teams_hostile(devourer_team, s2sdk::GetClientTeam(slot) as i32, ffa) {
            continue;
        }
        let victim_eye = s2sdk::GetClientEyePosition(slot);
        let delta = vec_sub(victim_eye, eye_pos);
        let dist_sq = vec_len_sq(delta);
        if !dist_sq.is_finite() || dist_sq <= 0.001 || dist_sq > range_sq {
            continue;
        }
        let dist = dist_sq.sqrt();
        let dot = vec_dot(view_fwd, delta) / dist;
        if dot < DEVOUR_CONE_MIN_DOT {
            continue;
        }
        if !runtime.devour_victim_eligible(candidate, candidate_task) {
            continue;
        }
        if !spatial_transfer::visible_use_point(devourer, eye_pos, victim_eye, [devourer.pawn_handle, candidate.pawn_handle]) {
            continue;
        }
        if best.is_none_or(|(best_dist, _)| dist_sq < best_dist) {
            best = Some((dist_sq, candidate));
        }
    }
    best.map(|(_, player)| player)
}

fn restore_victim_entity(pawn: i32, saved_move_type: MoveType, destination: Option<Vec3>) {
    let _ = native::SetPlayerFootstepsSuppressed(pawn, false);
    if s2sdk::IsValidEntHandle(pawn) {
        let safe_move = if saved_move_type == MoveType::None {
            MoveType::Walk
        } else {
            saved_move_type
        };
        s2sdk::SetEntityMoveType(pawn, safe_move);
        s2sdk::SetEntityAbsVelocity(pawn, &Vec3::default());
        if let Some(origin) = destination {
            s2sdk::TeleportEntity(pawn, &origin, &UNCHANGED_ANGLES, &Vec3::default());
        }
    }
}

pub(crate) fn execute_digest(action: DigestAction) -> Result<(), Fault> {
    struct Clear(DigestAuthorization);
    impl Drop for Clear {
        fn drop(&mut self) {
            DIGEST_FINISHING.set(self.0);
        }
    }
    let source = action.devourer.player.pawn_handle as i32;
    let victim = action.victim.player.pawn_handle as i32;
    if !s2sdk::IsValidEntHandle(victim) || !s2sdk::IsClientAlive(action.victim.player.slot) {
        return Ok(());
    }
    let _clear = Clear(DIGEST_FINISHING.replace(Some((victim, source))));
    let health = s2sdk::GetClientHealth(action.victim.player.slot);
    with_internal_damage_context(
        InternalDamageContext {
            victim,
            attacker: source,
            inflictor: source,
            weapon: action.weapon,
            victim_slot: action.victim.player.slot,
            attacker_slot: action.devourer.player.slot,
            headshot: false,
            check_protection: false,
            suppress_lifesteal: true,
            random_heal: None,
            death_weapon: Some(DEATH_WEAPON.into()),
        },
        || {
            apply_native_damage(
                NativeDamageCall {
                    victim,
                    attacker: source,
                    inflictor: source,
                    force: &Vec3::default(),
                    position: &s2sdk::GetEntityAbsOrigin(victim),
                    amount: (health.max(1) as f32 * 10.0).max(1000.0),
                    damage_type: 0,
                    weapon: action.weapon,
                    skip_plugin_rules: true,
                },
                Mechanism::Devour,
                "devour digest damage failed",
            )
            .map(|_| ())
        },
    )
}

impl Runtime {
    fn devour_active(&self) -> bool {
        self.controller.enabled()
            && self.effects_ready
            && self.faults.capabilities().devour
            && self.controller.phase() == Phase::Running
            && self.controller.current_mode().is_some_and(|mode| !mode.world.boss_battle.is_some())
    }

    fn devour_settings(&self, player: LivePlayer) -> Option<&DevourSettings> {
        self.player_state(player)?.mechanisms.devour.as_ref()
    }

    fn devour_victim_eligible(&self, victim: LivePlayer, victim_task: PlayerTask) -> bool {
        if self.devour.is_victim_slot(victim.slot) || self.devour.holds_any(victim_task) {
            return false;
        }
        let now = s2sdk::GetGameTime();
        if self
            .devour
            .re_devour_immunity
            .get(&(victim.pawn_handle as u32))
            .is_some_and(|&until| now < until)
        {
            return false;
        }
        if spatial_transfer::defusing(victim)
            || carrying_c4(victim.slot)
            || carrying_hostage(victim.pawn_handle)
            || self.stasis_targets(victim_task, victim)
        {
            return false;
        }
        true
    }

    fn devour_pair_eligible(&self, devourer: LivePlayer, victim: LivePlayer) -> Option<(PlayerTask, PlayerTask, DevourSettings)> {
        if !self.devour_active() || devourer.slot == victim.slot || self.devour.is_victim_slot(devourer.slot) {
            return None;
        }
        let devourer_task = self.combat_task(devourer)?;
        let victim_task = self.combat_task(victim)?;
        let settings = self.devour_settings(devourer)?.clone();
        if self.devour.held_count(devourer_task) >= usize::from(settings.max_held) {
            return None;
        }
        let now = s2sdk::GetGameTime();
        if self
            .devour
            .cooldowns
            .get(&(devourer.pawn_handle as u32))
            .is_some_and(|&until| now < until)
        {
            return None;
        }
        if spatial_transfer::defusing(devourer) {
            return None;
        }
        let Ok(ffa) = teammates_are_enemies() else {
            return None;
        };
        if !teams_hostile(s2sdk::GetClientTeam(devourer.slot) as i32, s2sdk::GetClientTeam(victim.slot) as i32, ffa) {
            return None;
        }
        if !self.devour_victim_eligible(victim, victim_task) {
            return None;
        }
        Some((devourer_task, victim_task, settings))
    }

    pub(crate) fn devour_victim_protected(&self, victim_pawn: i32, attacker_pawn: i32) -> bool {
        self.devour.victim_protected(victim_pawn, attacker_pawn)
    }

    pub(crate) fn devour_belly_chat(&self, slot: i32, raw_message: &str) -> Option<(String, Vec<i32>)> {
        let text = raw_message.trim();
        if text.is_empty() {
            return Some((String::new(), Vec::new()));
        }
        let (sender_name, recipients) = self.devour.belly_chat_recipients(slot)?;
        let formatted_recipients = recipients.into_iter().filter(|&r| s2sdk::IsClientInGame(r)).collect::<Vec<_>>();
        let _ = sender_name;
        Some((text.to_string(), formatted_recipients))
    }

    pub(crate) fn render_devour_belly_chat(&self, sender_slot: i32, recipient_slot: i32, message: &str) -> String {
        let sender_name = s2sdk::GetClientName(sender_slot).to_string();
        self.text(recipient_slot, "devour.belly_chat", &[("sender", &sender_name), ("message", message)])
    }

    pub(crate) fn observe_devour_use_target(&mut self, pawn_handle: i32, target_handle: i32, in_use: bool) {
        let Some(devourer) = LivePlayer::resolve_pawn_owner(pawn_handle) else {
            return;
        };
        if self.controllers.get(&devourer.slot) != Some(&devourer.controller_handle) {
            return;
        }
        if !in_use {
            self.devour.use_held.remove(&devourer.slot);
            return;
        }
        if self.devour.use_held.contains(&devourer.slot) {
            return;
        }
        if target_handle != -1 || !self.devour_active() || self.devour.is_victim_slot(devourer.slot) {
            return;
        }
        let Some(devourer_task) = self.combat_task(devourer) else { return };
        let Some(settings) = self.devour_settings(devourer).cloned() else {
            return;
        };
        if !matches!(settings.trigger, DevourTrigger::Use | DevourTrigger::Both) {
            return;
        }
        if self.devour.held_count(devourer_task) >= usize::from(settings.max_held) || spatial_transfer::defusing(devourer) {
            return;
        }
        let now = s2sdk::GetGameTime();
        if self
            .devour
            .cooldowns
            .get(&(devourer.pawn_handle as u32))
            .is_some_and(|&until| now < until)
        {
            return;
        }
        let Ok(ffa) = teammates_are_enemies() else { return };
        let Some(victim) = find_use_target(self, devourer, &settings, ffa) else {
            return;
        };
        let Some(victim_task) = self.combat_task(victim) else { return };
        self.devour.use_held.insert(devourer.slot);
        self.engine_actions.push(EngineAction::Devour(Action::Capture {
            devourer: devourer_task,
            victim: victim_task,
        }));
    }

    pub(crate) fn try_devour_knife_hit(&mut self, players: &DamagePlayers) -> bool {
        let (Some(devourer), Some(victim)) = (players.attacker, players.victim) else {
            return false;
        };
        let Some((devourer_task, victim_task, settings)) = self.devour_pair_eligible(devourer, victim) else {
            return false;
        };
        if !matches!(settings.trigger, DevourTrigger::KnifeHit | DevourTrigger::Both) {
            return false;
        }
        self.engine_actions.push(EngineAction::Devour(Action::Capture {
            devourer: devourer_task,
            victim: victim_task,
        }));
        true
    }

    pub(crate) fn devour_action_valid(&self, action: &Action) -> bool {
        match action {
            Action::Capture { devourer, victim } => {
                self.owned_live_task_player(*devourer).is_some() && self.owned_live_task_player(*victim).is_some()
            }
            Action::Digest(digest) => self.devour_active() && self.owned_live_task_player(digest.victim).is_some(),
        }
    }

    pub(crate) fn execute_devour_capture(&mut self, devourer_task: PlayerTask, victim_task: PlayerTask) {
        let Some(devourer) = self.owned_live_task_player(devourer_task) else {
            return;
        };
        let Some(victim) = self.owned_live_task_player(victim_task) else {
            return;
        };
        let Some((_, _, settings)) = self.devour_pair_eligible(devourer, victim) else {
            return;
        };

        if let Some(effect) = self.effects.get_mut(&victim.slot)
            && !effect.acquire_devour_leases()
        {
            return;
        }

        let saved_origin = s2sdk::GetEntityAbsOrigin(victim.pawn_handle);
        let saved_move_type = s2sdk::GetEntityMoveType(victim.pawn_handle);
        let devourer_origin = s2sdk::GetEntityAbsOrigin(devourer.pawn_handle);
        let Some(isolated_origin) = choose_isolated_destination(
            victim,
            saved_origin,
            devourer_origin,
            &settings,
            self.controller.map_name(),
            self.devour.sessions.len(),
        ) else {
            if let Some(effect) = self.effects.get_mut(&victim.slot) {
                effect.release_devour_leases();
            }
            self.record_fault(Fault::operation_for_slot(
                "devour.capture",
                victim.slot,
                "could not find a safe isolated devour destination",
            ));
            return;
        };

        let body = match BodyRender::capture_hidden(victim.pawn_handle) {
            Ok(body) => body,
            Err(error) => {
                if let Some(effect) = self.effects.get_mut(&victim.slot) {
                    effect.release_devour_leases();
                }
                self.record_fault(Fault::mechanism(Mechanism::Devour, error));
                return;
            }
        };

        if !self.target_attack_callback_attempted {
            self.target_attack_callback_attempted = true;
            if !super::set_target_attack_callback(true) {
                let _ = body.restore();
                if let Some(effect) = self.effects.get_mut(&victim.slot) {
                    effect.release_devour_leases();
                }
                self.handle_fault(Fault::mechanism(Mechanism::Devour, "could not register target attack callback"));
                return;
            }
        }

        let _ = native::SetPlayerFootstepsSuppressed(victim.pawn_handle, true);
        s2sdk::TeleportEntity(victim.pawn_handle, &isolated_origin, &UNCHANGED_ANGLES, &Vec3::default());
        s2sdk::SetEntityMoveType(victim.pawn_handle, MoveType::None);
        s2sdk::SetEntityAbsVelocity(victim.pawn_handle, &Vec3::default());

        let now = s2sdk::GetGameTime();
        let mut session = VictimSession {
            devourer: devourer_task,
            victim: victim_task,
            settings: settings.clone(),
            digest_at: now + settings.digest_seconds,
            saved_origin,
            saved_move_type,
            body: Some(body),
            camera: ThirdPerson::default(),
            leases_claimed: true,
        };

        if let Err(fault) = session.camera.update(
            victim,
            CameraPlacement::FollowTarget {
                target_pawn: devourer.pawn_handle,
                distance: FOLLOW_CAMERA_DISTANCE,
                height: FOLLOW_CAMERA_HEIGHT,
            },
            &|| true,
        ) {
            let _ = session.camera.restore();
            if let Some(body) = session.body.take() {
                let _ = body.restore();
            }
            restore_victim_entity(victim.pawn_handle, saved_move_type, Some(saved_origin));
            if let Some(effect) = self.effects.get_mut(&victim.slot) {
                effect.release_devour_leases();
            }
            self.handle_fault(fault);
            return;
        }

        self.devour.last_devourer_origin.insert(devourer.slot, devourer_origin);
        self.devour.cooldowns.insert(devourer.pawn_handle as u32, now + settings.cooldown_seconds);
        self.devour.sessions.insert(victim.slot, session);

        if let Err(fault) = self.devour.sync_transmit() {
            self.eject_victim_session(victim.slot, true);
            self.handle_fault(fault);
            return;
        }
        self.devour.sync_comms();
        if let Ok(ffa) = teammates_are_enemies() {
            self.devour.clamp_last_enemy_deadlines(devourer_task, ffa, now);
        }
        self.sync_devour_carrier_modifiers(devourer_task);

        let victim_name = s2sdk::GetClientName(victim.slot).to_string();
        let devourer_name = s2sdk::GetClientName(devourer.slot).to_string();
        self.say(devourer.slot, "devour.swallowed_attacker", &[("victim", &victim_name)]);
        self.say(victim.slot, "devour.swallowed_victim", &[("attacker", &devourer_name)]);
    }

    fn sync_devour_carrier_modifiers(&mut self, devourer: PlayerTask) {
        let count = self.devour.held_count(devourer);
        let speed_scale = if count == 0 {
            None
        } else {
            self.devour
                .sessions
                .values()
                .find(|s| s.devourer == devourer)
                .map(|s| s.settings.carrier_speed_multiplier)
        };
        if let Some(effect) = self.effects.get_mut(&devourer.player.slot)
            && effect.identity == devourer.player
            && effect.round == devourer.round
        {
            effect.set_devour_speed_scale(speed_scale);
        }

        let target_scale = if count == 0 {
            None
        } else {
            self.devour.sessions.values().find(|s| s.devourer == devourer).and_then(|s| {
                let per = s.settings.carrier_scale_per_victim;
                (per > 0.0).then_some((1.0 + count as f32 * per).min(MAX_CARRIER_SCALE))
            })
        };
        if let Err(fault) = self.public_properties.set_devour_carrier_scale(devourer, target_scale) {
            self.record_fault(fault);
        }
    }

    fn eject_victim_with_anchor(&mut self, victim_slot: i32, relocate: bool, anchor_origin: Option<Vec3>, phase: f32, notify: bool) {
        let Some(mut session) = self.devour.sessions.remove(&victim_slot) else {
            return;
        };
        let devourer_task = session.devourer;
        let victim_task = session.victim;
        let pawn = victim_task.player.pawn_handle as i32;

        if let Err(fault) = session.camera.restore() {
            self.record_fault(fault);
        }
        if let Some(body) = session.body.take()
            && let Err(error) = body.restore()
        {
            self.record_fault(Fault::mechanism(Mechanism::Devour, error));
        }

        let destination = if relocate {
            LivePlayer::resolve(victim_slot).filter(|p| p.pawn_handle == pawn).map(|victim_live| {
                let devourer_live = self.owned_live_task_player(devourer_task);
                let anchor = devourer_live
                    .map(|d| s2sdk::GetEntityAbsOrigin(d.pawn_handle))
                    .or(anchor_origin)
                    .or_else(|| self.devour.last_devourer_origin.get(&devourer_task.player.slot).copied())
                    .unwrap_or(session.saved_origin);
                choose_ejection_destination(
                    victim_live,
                    devourer_live,
                    anchor,
                    session.saved_origin,
                    &session.settings,
                    self.controller.map_name(),
                    phase,
                )
            })
        } else {
            None
        };

        restore_victim_entity(pawn, session.saved_move_type, destination);
        if session.leases_claimed
            && let Some(effect) = self.effects.get_mut(&victim_slot)
            && effect.identity == victim_task.player
            && effect.round == victim_task.round
        {
            effect.release_devour_leases();
        }
        let now = s2sdk::GetGameTime();
        if session.settings.release_immunity_seconds > 0.0 {
            self.devour
                .re_devour_immunity
                .insert(victim_task.player.pawn_handle, now + session.settings.release_immunity_seconds);
        }
        if let Err(fault) = self.devour.sync_transmit() {
            self.record_fault(fault);
        }
        self.devour.sync_comms();
        self.sync_devour_carrier_modifiers(devourer_task);
        if notify && s2sdk::IsClientInGame(victim_slot) {
            self.say(victim_slot, "devour.ejected_victim", &[]);
        }
    }

    pub(crate) fn eject_victim_session(&mut self, victim_slot: i32, relocate: bool) {
        self.eject_victim_with_anchor(victim_slot, relocate, None, 0.0, relocate);
    }

    fn eject_devourer_victims(&mut self, devourer_slot: i32, relocate: bool) {
        let victims = self
            .devour
            .sessions
            .iter()
            .filter_map(|(&victim_slot, s)| (s.devourer.player.slot == devourer_slot).then_some(victim_slot))
            .collect::<Vec<_>>();
        if victims.is_empty() {
            return;
        }
        let anchor = LivePlayer::resolve(devourer_slot)
            .map(|p| s2sdk::GetEntityAbsOrigin(p.pawn_handle))
            .or_else(|| self.devour.last_devourer_origin.get(&devourer_slot).copied());
        let count = victims.len();
        for (idx, victim_slot) in victims.into_iter().enumerate() {
            let phase = (idx as f32) * std::f32::consts::TAU / (count as f32);
            self.eject_victim_with_anchor(victim_slot, relocate, anchor, phase, relocate);
        }
    }

    pub(crate) fn update_devour(&mut self, now: f32, actions: &mut Vec<EngineAction>) {
        if !self.devour_active() {
            self.devour_cleanup_all(true);
            return;
        }
        if (!self.devour.sessions.is_empty() || !self.devour.comms.is_clean())
            && BellyComms::current_humans().is_some_and(|humans| humans != self.devour.comms.last_humans)
        {
            self.devour.sync_comms();
        }
        self.devour.release_use_buttons();
        let mut stale = Vec::new();
        let mut due_digest = Vec::new();
        let mut faults = Vec::new();
        let mut devourers: Vec<(PlayerTask, LivePlayer)> = Vec::new();

        for (&victim_slot, session) in &mut self.devour.sessions {
            let Some(devourer_live) =
                LivePlayer::resolve(session.devourer.player.slot).filter(|p| p.pawn_handle as u32 == session.devourer.player.pawn_handle)
            else {
                stale.push(victim_slot);
                continue;
            };
            let Some(victim_live) = LivePlayer::resolve(victim_slot).filter(|p| p.pawn_handle as u32 == session.victim.player.pawn_handle) else {
                stale.push(victim_slot);
                continue;
            };
            if !devourers.iter().any(|(task, _)| *task == session.devourer) {
                devourers.push((session.devourer, devourer_live));
            }

            if now >= session.digest_at {
                due_digest.push(victim_slot);
                continue;
            }
            if session.camera.needs_target_update(victim_live, devourer_live.pawn_handle)
                && let Err(fault) = session.camera.update(
                    victim_live,
                    CameraPlacement::FollowTarget {
                        target_pawn: devourer_live.pawn_handle,
                        distance: FOLLOW_CAMERA_DISTANCE,
                        height: FOLLOW_CAMERA_HEIGHT,
                    },
                    &|| true,
                )
            {
                faults.push(fault);
            }
        }
        for fault in faults {
            self.record_fault(fault);
        }

        for (devourer_task, devourer_live) in devourers {
            self.devour
                .last_devourer_origin
                .insert(devourer_task.player.slot, s2sdk::GetEntityAbsOrigin(devourer_live.pawn_handle));
            if let Ok(ffa) = teammates_are_enemies() {
                self.devour.clamp_last_enemy_deadlines(devourer_task, ffa, now);
            }
        }
        for victim_slot in stale {
            self.eject_victim_session(victim_slot, true);
        }
        for victim_slot in due_digest {
            if let Some(action) = self.prepare_devour_digest(victim_slot) {
                actions.push(EngineAction::Devour(Action::Digest(action)));
            }
        }
    }

    fn prepare_devour_digest(&mut self, victim_slot: i32) -> Option<DigestAction> {
        let mut session = self.devour.sessions.remove(&victim_slot)?;
        let devourer_task = session.devourer;
        let victim_task = session.victim;
        let pawn = victim_task.player.pawn_handle as i32;

        if let Err(fault) = session.camera.restore() {
            self.record_fault(fault);
        }
        if let Some(body) = session.body.take() {
            self.death_presentation.retain_body(body, Mechanism::Devour);
        } else if let Err(fault) = self.death_presentation.hide_body(pawn, Mechanism::Devour) {
            self.record_fault(fault);
        }
        if let Err(fault) = self.death_presentation.suppress_ragdoll(pawn) {
            self.record_fault(fault);
        }
        let anchor = self
            .owned_live_task_player(devourer_task)
            .map(|d| s2sdk::GetEntityAbsOrigin(d.pawn_handle))
            .or_else(|| self.devour.last_devourer_origin.get(&devourer_task.player.slot).copied())
            .unwrap_or(session.saved_origin);
        let fallback_origin = LivePlayer::resolve(victim_slot)
            .filter(|p| p.pawn_handle == pawn)
            .map(|victim_live| {
                let devourer_live = self.owned_live_task_player(devourer_task);
                choose_ejection_destination(
                    victim_live,
                    devourer_live,
                    anchor,
                    session.saved_origin,
                    &session.settings,
                    self.controller.map_name(),
                    0.0,
                )
            })
            .unwrap_or(session.saved_origin);
        restore_victim_entity(pawn, session.saved_move_type, None);
        if session.leases_claimed
            && let Some(effect) = self.effects.get_mut(&victim_slot)
            && effect.identity == victim_task.player
            && effect.round == victim_task.round
        {
            effect.release_devour_leases();
        }
        if let Err(fault) = self.devour.sync_transmit() {
            self.record_fault(fault);
        }
        self.devour.sync_comms();
        self.sync_devour_carrier_modifiers(devourer_task);

        let weapon = s2sdk::GetClientActiveWeapon(devourer_task.player.slot);
        Some(DigestAction {
            devourer: devourer_task,
            victim: victim_task,
            weapon,
            heal_on_kill: session.settings.heal_on_kill,
            heal_cap_hp: session.settings.heal_cap_hp,
            fallback_origin_bits: [fallback_origin.x.to_bits(), fallback_origin.y.to_bits(), fallback_origin.z.to_bits()],
            saved_move_type: session.saved_move_type,
        })
    }

    pub(crate) fn finish_devour_digest(&mut self, action: DigestAction) {
        if !s2sdk::IsClientAlive(action.victim.player.slot) {
            if action.heal_on_kill > 0
                && let Some(devourer) = self.owned_live_task_player(action.devourer)
            {
                let current = s2sdk::GetClientHealth(devourer.slot);
                if current > 0 && current < action.heal_cap_hp {
                    s2sdk::SetClientHealth(devourer.slot, (current + action.heal_on_kill).min(action.heal_cap_hp));
                }
            }
            let victim_name = s2sdk::GetClientName(action.victim.player.slot).to_string();
            let devourer_name = s2sdk::GetClientName(action.devourer.player.slot).to_string();
            if s2sdk::IsClientInGame(action.devourer.player.slot) {
                self.say(action.devourer.player.slot, "devour.digested_attacker", &[("victim", &victim_name)]);
            }
            if s2sdk::IsClientInGame(action.victim.player.slot) {
                self.say(action.victim.player.slot, "devour.digested_victim", &[("attacker", &devourer_name)]);
            }
        } else {
            if LivePlayer::resolve(action.victim.player.slot).is_some_and(|p| p.pawn_handle == action.victim.player.pawn_handle as i32) {
                let fallback = Vec3::from(action.fallback_origin_bits.map(f32::from_bits));
                restore_victim_entity(action.victim.player.pawn_handle as i32, action.saved_move_type, Some(fallback));
            }
            if let Err(fault) = self
                .death_presentation
                .restore_bodies(|handle| handle == action.victim.player.pawn_handle as i32)
            {
                self.record_fault(fault);
            }
        }
    }

    pub(crate) fn devour_player_died(&mut self, slot: i32) {
        self.devour.use_held.remove(&slot);
        if self.devour.sessions.is_empty() {
            return;
        }
        self.eject_victim_session(slot, false);
        self.eject_devourer_victims(slot, true);
        self.devour.last_devourer_origin.remove(&slot);
        if self.devour.sessions.is_empty() {
            return;
        }
        let now = s2sdk::GetGameTime();
        if let Ok(ffa) = teammates_are_enemies() {
            let mut tasks = Vec::new();
            for s in self.devour.sessions.values() {
                if !tasks.contains(&s.devourer) {
                    tasks.push(s.devourer);
                }
            }
            for task in tasks {
                self.devour.clamp_last_enemy_deadlines(task, ffa, now);
            }
        }
    }

    pub(crate) fn devour_player_left(&mut self, slot: i32, victim_relocate: bool, devourer_relocate: bool) {
        self.devour.use_held.remove(&slot);
        if self.devour.sessions.is_empty() {
            return;
        }
        self.eject_victim_session(slot, victim_relocate);
        self.eject_devourer_victims(slot, devourer_relocate);
        self.devour.last_devourer_origin.remove(&slot);
        if self.devour.sessions.is_empty() {
            return;
        }
        let now = s2sdk::GetGameTime();
        if let Ok(ffa) = teammates_are_enemies() {
            let mut tasks = Vec::new();
            for s in self.devour.sessions.values() {
                if !tasks.contains(&s.devourer) {
                    tasks.push(s.devourer);
                }
            }
            for task in tasks {
                self.devour.clamp_last_enemy_deadlines(task, ffa, now);
            }
        }
    }

    pub(crate) fn devour_cleanup_all(&mut self, relocate: bool) {
        let slots = self.devour.sessions.keys().copied().collect::<Vec<_>>();
        for slot in slots {
            self.eject_victim_session(slot, relocate);
        }
        self.devour.use_held.clear();
        self.devour.last_devourer_origin.clear();
        self.devour.cooldowns.clear();
        self.devour.re_devour_immunity.clear();
        if !self.devour.comms.is_clean() {
            self.devour.comms.clear();
        }
        if !self.devour.transmit.is_empty()
            && let Err(fault) = self.devour.transmit.clear().map_err(|error| Fault::mechanism(Mechanism::Devour, error))
        {
            self.record_fault(fault);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use funrounds_core::{Capabilities, PlayerTracker, RoundGeneration, v2::RoundController};
    use std::sync::Mutex;

    fn test_task(tracker: &mut PlayerTracker, round: RoundGeneration, slot: i32, pawn: u32) -> PlayerTask {
        let _ = tracker.connect(slot);
        let player = tracker.spawn(slot, 1, pawn).expect("test spawn");
        PlayerTask { round, player }
    }

    struct ResetMockImports;
    impl Drop for ResetMockImports {
        fn drop(&mut self) {
            unsafe {
                s2sdk::__s2sdk_GetMaxClients = None;
                s2sdk::__s2sdk_IsClientInGame = None;
                s2sdk::__s2sdk_IsFakeClient = None;
                s2sdk::__s2sdk_GetClientSteamID64 = None;
                s2sdk::__s2sdk_GetClientListening = None;
                s2sdk::__s2sdk_SetClientListening = None;
                s2sdk::__s2sdk_GetClientChatListening = None;
                s2sdk::__s2sdk_SetClientChatListening = None;
                s2sdk::__s2sdk_GetClientTeam = None;
                s2sdk::__s2sdk_IsClientAlive = None;
                s2sdk::__s2sdk_IsValidEntHandle = None;
                s2sdk::__s2sdk_GetClientPawn = None;
                s2sdk::__s2sdk_PlayerSlotToEntHandle = None;
                s2sdk::__s2sdk_EntHandleToEntPointer = None;
                s2sdk::__s2sdk_EntPointerToEntHandle = None;
                s2sdk::__s2sdk_GetClientHealth = None;
                s2sdk::__s2sdk_GetClientName = None;
                s2sdk::__s2sdk_GetClientWeapons = None;
                s2sdk::__s2sdk_GetEntityClassname = None;
                s2sdk::__s2sdk_GetGameTime = None;
                s2sdk::__s2sdk_TeleportEntity = None;
                s2sdk::__s2sdk_SetEntityMoveType = None;
                s2sdk::__s2sdk_SetEntityAbsVelocity = None;
                s2sdk::__s2sdk_GetClientButtons = None;
                native::__imomoe_native_base_SetPlayerFootstepsSuppressed = None;
            }
        }
    }

    #[test]
    fn belly_comms_isolates_victims_respects_admin_mutes_and_restores_on_ejection() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetMockImports;
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();

        static VOICE: Mutex<BTreeMap<(i32, i32), ListenOverride>> = Mutex::new(BTreeMap::new());
        static CHAT: Mutex<BTreeMap<(i32, i32), ListenOverride>> = Mutex::new(BTreeMap::new());

        unsafe extern "C" fn max_clients() -> i32 {
            4
        }
        unsafe extern "C" fn in_game(slot: i32) -> bool {
            (0..4).contains(&slot)
        }
        unsafe extern "C" fn fake_client(_: i32) -> bool {
            false
        }
        unsafe extern "C" fn steam_id(slot: i32) -> u64 {
            76561198000000000 + slot as u64 + 1
        }
        unsafe extern "C" fn get_voice(r: i32, s: i32) -> ListenOverride {
            VOICE.lock().unwrap().get(&(r, s)).copied().unwrap_or(ListenOverride::Default)
        }
        unsafe extern "C" fn set_voice(r: i32, s: i32, v: ListenOverride) {
            VOICE.lock().unwrap().insert((r, s), v);
        }
        unsafe extern "C" fn get_chat(r: i32, s: i32) -> ListenOverride {
            CHAT.lock().unwrap().get(&(r, s)).copied().unwrap_or(ListenOverride::Default)
        }
        unsafe extern "C" fn set_chat(r: i32, s: i32, v: ListenOverride) {
            CHAT.lock().unwrap().insert((r, s), v);
        }

        VOICE.lock().unwrap().clear();
        CHAT.lock().unwrap().clear();
        // Pre-existing admin voice mute from victim 2 to devourer 0 must remain muted.
        VOICE.lock().unwrap().insert((2, 0), ListenOverride::Mute);

        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(in_game);
            s2sdk::__s2sdk_IsFakeClient = Some(fake_client);
            s2sdk::__s2sdk_GetClientSteamID64 = Some(steam_id);
            s2sdk::__s2sdk_GetClientListening = Some(get_voice);
            s2sdk::__s2sdk_SetClientListening = Some(set_voice);
            s2sdk::__s2sdk_GetClientChatListening = Some(get_chat);
            s2sdk::__s2sdk_SetClientChatListening = Some(set_chat);
        }

        let mut comms = BellyComms::default();
        // Devourer = 0, Victims = [1, 2], Outsider = 3
        comms.sync(&[(0, vec![1, 2])]);

        let v = VOICE.lock().unwrap().clone();
        let c = CHAT.lock().unwrap().clone();
        assert_eq!(v.get(&(0, 1)).copied(), Some(ListenOverride::Hear));
        assert_eq!(v.get(&(1, 0)).copied(), Some(ListenOverride::Hear));
        assert_eq!(v.get(&(1, 2)).copied(), Some(ListenOverride::Hear));
        // Admin mute preserved
        assert_eq!(v.get(&(2, 0)).copied(), Some(ListenOverride::Mute));
        assert_eq!(v.get(&(0, 2)).copied(), Some(ListenOverride::Hear));
        // Victims isolated from outsider 3; devourer 0 <-> outsider 3 untouched!
        assert_eq!(v.get(&(1, 3)).copied(), Some(ListenOverride::Mute));
        assert_eq!(v.get(&(3, 1)).copied(), Some(ListenOverride::Mute));
        assert_eq!(c.get(&(2, 3)).copied(), Some(ListenOverride::Mute));
        assert_eq!(c.get(&(3, 2)).copied(), Some(ListenOverride::Mute));
        assert!(!v.contains_key(&(0, 3)));
        assert!(!c.contains_key(&(0, 3)));

        // Eject victim 1; victim 2 remains isolated.
        comms.sync(&[(0, vec![2])]);
        let v2 = VOICE.lock().unwrap().clone();
        let c2 = CHAT.lock().unwrap().clone();
        assert_eq!(v2.get(&(1, 3)).copied(), Some(ListenOverride::Default));
        assert_eq!(c2.get(&(1, 3)).copied(), Some(ListenOverride::Default));
        assert_eq!(v2.get(&(2, 3)).copied(), Some(ListenOverride::Mute));

        // Clear restores all baselines including admin mute.
        comms.clear();
        assert!(comms.is_clean());
        assert_eq!(VOICE.lock().unwrap().get(&(2, 0)).copied(), Some(ListenOverride::Mute));
        assert_eq!(VOICE.lock().unwrap().get(&(2, 3)).copied(), Some(ListenOverride::Default));
        assert_eq!(CHAT.lock().unwrap().get(&(2, 3)).copied(), Some(ListenOverride::Default));
    }

    #[test]
    fn last_enemy_max_seconds_clamps_digest_deadline_when_no_free_enemies_remain() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetMockImports;
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();

        unsafe extern "C" fn max_clients() -> i32 {
            2
        }
        unsafe extern "C" fn in_game(slot: i32) -> bool {
            (0..2).contains(&slot)
        }
        unsafe extern "C" fn team(slot: i32) -> s2sdk::CSTeam {
            if slot == 0 { s2sdk::CSTeam::T } else { s2sdk::CSTeam::CT }
        }
        unsafe extern "C" fn alive(slot: i32) -> bool {
            (0..2).contains(&slot)
        }
        unsafe extern "C" fn valid(h: i32) -> bool {
            h > 0
        }
        unsafe extern "C" fn pawn(slot: i32) -> usize {
            (200 + slot) as usize
        }
        unsafe extern "C" fn ctrl(slot: i32) -> i32 {
            100 + slot
        }
        unsafe extern "C" fn to_ptr(h: i32) -> usize {
            h as usize
        }
        unsafe extern "C" fn to_handle(p: usize) -> i32 {
            p as i32
        }
        unsafe extern "C" fn health(_: i32) -> i32 {
            100
        }

        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(in_game);
            s2sdk::__s2sdk_GetClientTeam = Some(team);
            s2sdk::__s2sdk_IsClientAlive = Some(alive);
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_GetClientPawn = Some(pawn);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(ctrl);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_ptr);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
            s2sdk::__s2sdk_GetClientHealth = Some(health);
        }

        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut tracker = PlayerTracker::default();
        let devourer = test_task(&mut tracker, round, 0, 200);
        let victim = test_task(&mut tracker, round, 1, 201);
        let mut state = State::default();
        let settings = DevourSettings {
            digest_seconds: 15.0,
            last_enemy_max_seconds: 3.5,
            ..DevourSettings::default()
        };
        state.sessions.insert(
            1,
            VictimSession {
                devourer,
                victim,
                settings,
                digest_at: 25.0,
                saved_origin: Vec3::default(),
                saved_move_type: MoveType::Walk,
                body: None,
                camera: ThirdPerson::default(),
                leases_claimed: false,
            },
        );

        state.clamp_last_enemy_deadlines(devourer, false, 10.0);
        assert_eq!(state.sessions[&1].digest_at, 13.5);
    }

    #[test]
    fn eligibility_blocks_c4_carrier_immune_player_and_cycle() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetMockImports;
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();

        unsafe extern "C" fn mock_valid(handle: i32) -> bool {
            handle == 500
        }
        unsafe extern "C" fn mock_weapons(_: i32) -> plugify::Arr<i32> {
            plugify::Arr::from(vec![500])
        }
        unsafe extern "C" fn mock_class(handle: i32) -> Str {
            if handle == 500 { Str::from_str("weapon_c4") } else { Str::from_str("") }
        }
        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = Some(mock_valid);
            s2sdk::__s2sdk_GetClientWeapons = Some(mock_weapons);
            s2sdk::__s2sdk_GetEntityClassname = Some(mock_class);
        }
        assert!(carrying_c4(1));

        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut tracker = PlayerTracker::default();
        let p0 = test_task(&mut tracker, round, 0, 200);
        let p1 = test_task(&mut tracker, round, 1, 201);
        let mut state = State::default();
        state.re_devour_immunity.insert(201, 25.0);
        assert!(state.re_devour_immunity.get(&201).is_some_and(|&until| 20.0 < until));
        assert!(!state.re_devour_immunity.get(&201).is_some_and(|&until| 26.0 < until));

        state.sessions.insert(
            1,
            VictimSession {
                devourer: p0,
                victim: p1,
                settings: DevourSettings::default(),
                digest_at: 20.0,
                saved_origin: Vec3::default(),
                saved_move_type: MoveType::Walk,
                body: None,
                camera: ThirdPerson::default(),
                leases_claimed: false,
            },
        );
        // p0 already holds a victim so p0 is ineligible to become a victim (cycle prevention).
        assert!(state.holds_any(p0));
        assert!(state.is_victim_slot(1));
        assert!(state.victim_protected(201, 200));
        assert!(!is_authorized_digest_damage(201, 200));
    }

    #[test]
    fn belly_chat_routes_only_to_devourer_and_same_belly_victims() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetMockImports;
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();

        let round = RoundController::new(None, Capabilities::default()).unwrap().generation();
        let mut tracker = PlayerTracker::default();
        let p0 = test_task(&mut tracker, round, 0, 200);
        let p1 = test_task(&mut tracker, round, 1, 201);
        let p2 = test_task(&mut tracker, round, 2, 202);
        let mut state = State::default();
        state.sessions.insert(
            1,
            VictimSession {
                devourer: p0,
                victim: p1,
                settings: DevourSettings::default(),
                digest_at: 20.0,
                saved_origin: Vec3::default(),
                saved_move_type: MoveType::Walk,
                body: None,
                camera: ThirdPerson::default(),
                leases_claimed: false,
            },
        );
        state.sessions.insert(
            2,
            VictimSession {
                devourer: p0,
                victim: p2,
                settings: DevourSettings::default(),
                digest_at: 22.0,
                saved_origin: Vec3::default(),
                saved_move_type: MoveType::Walk,
                body: None,
                camera: ThirdPerson::default(),
                leases_claimed: false,
            },
        );

        unsafe extern "C" fn mock_name(slot: i32) -> Str {
            Str::from_str(&format!("P{slot}"))
        }
        unsafe {
            s2sdk::__s2sdk_GetClientName = Some(mock_name);
        }
        let (sender, recipients) = state.belly_chat_recipients(1).unwrap();
        assert_eq!(sender, "P1");
        assert_eq!(recipients, vec![0, 1, 2]);
        assert!(state.belly_chat_recipients(0).is_none());
    }

    #[test]
    fn restore_victim_entity_teleports_with_nan_angles() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetMockImports;
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();

        type TeleportRecord = (i32, [f32; 3], [f32; 3], [f32; 3]);
        static TELEPORTED: Mutex<Option<TeleportRecord>> = Mutex::new(None);
        static MOVETYPE_SET: Mutex<Option<(i32, MoveType)>> = Mutex::new(None);
        *TELEPORTED.lock().unwrap() = None;
        *MOVETYPE_SET.lock().unwrap() = None;

        unsafe extern "C" fn mock_valid(h: i32) -> bool {
            h == 201
        }
        unsafe extern "C" fn mock_move(h: i32, mv: MoveType) {
            *MOVETYPE_SET.lock().unwrap() = Some((h, mv));
        }
        unsafe extern "C" fn mock_vel(_: i32, _: &Vec3) {}
        unsafe extern "C" fn mock_tp(h: i32, origin: &Vec3, angles: &Vec3, vel: &Vec3) {
            *TELEPORTED.lock().unwrap() = Some((h, (*origin).into(), (*angles).into(), (*vel).into()));
        }
        unsafe extern "C" fn mock_footsteps(_: i32, _: bool) -> bool {
            true
        }

        unsafe {
            s2sdk::__s2sdk_IsValidEntHandle = Some(mock_valid);
            s2sdk::__s2sdk_SetEntityMoveType = Some(mock_move);
            s2sdk::__s2sdk_SetEntityAbsVelocity = Some(mock_vel);
            s2sdk::__s2sdk_TeleportEntity = Some(mock_tp);
            native::__imomoe_native_base_SetPlayerFootstepsSuppressed = Some(mock_footsteps);
        }

        let dest = Vec3 { x: 10.0, y: 20.0, z: 30.0 };
        restore_victim_entity(201, MoveType::None, Some(dest));
        assert_eq!(*MOVETYPE_SET.lock().unwrap(), Some((201, MoveType::Walk)));
        let (handle, origin, angles, vel) = TELEPORTED.lock().unwrap().expect("teleport called");
        assert_eq!(handle, 201);
        assert_eq!(origin, [10.0, 20.0, 30.0]);
        assert!(angles[0].is_nan() && angles[1].is_nan() && angles[2].is_nan());
        assert_eq!(vel, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn release_devour_use_buttons_clears_released_slots_and_keeps_held_slots() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetMockImports;
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();

        unsafe extern "C" fn max_clients() -> i32 {
            4
        }
        unsafe extern "C" fn in_game(slot: i32) -> bool {
            matches!(slot, 0 | 1)
        }
        unsafe extern "C" fn alive(slot: i32) -> bool {
            matches!(slot, 0 | 1)
        }
        unsafe extern "C" fn valid(h: i32) -> bool {
            matches!(h, 100 | 101 | 200 | 201)
        }
        unsafe extern "C" fn ctrl(slot: i32) -> i32 {
            100 + slot
        }
        unsafe extern "C" fn pawn(slot: i32) -> usize {
            (200 + slot) as usize
        }
        unsafe extern "C" fn to_ptr(h: i32) -> usize {
            h as usize
        }
        unsafe extern "C" fn to_handle(p: usize) -> i32 {
            p as i32
        }
        unsafe extern "C" fn buttons(slot: i32, _: i32) -> u64 {
            if slot == 0 { 1 << 5 } else { 0 }
        }

        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(in_game);
            s2sdk::__s2sdk_IsClientAlive = Some(alive);
            s2sdk::__s2sdk_IsValidEntHandle = Some(valid);
            s2sdk::__s2sdk_PlayerSlotToEntHandle = Some(ctrl);
            s2sdk::__s2sdk_GetClientPawn = Some(pawn);
            s2sdk::__s2sdk_EntHandleToEntPointer = Some(to_ptr);
            s2sdk::__s2sdk_EntPointerToEntHandle = Some(to_handle);
            s2sdk::__s2sdk_GetClientButtons = Some(buttons);
        }

        let mut state = State::default();
        state.use_held.insert(0); // still holding E
        state.use_held.insert(1); // released E
        state.use_held.insert(2); // disconnected / dead

        state.release_use_buttons();
        assert!(state.use_held.contains(&0));
        assert!(!state.use_held.contains(&1));
        assert!(!state.use_held.contains(&2));
    }

    #[test]
    fn belly_comms_preserves_admin_unmute_and_isolates_late_joiners() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let _reset = ResetMockImports;
        crate::test_support::init_plugify_strings();
        crate::test_support::init_plugify_int32_vectors();

        static VOICE: Mutex<BTreeMap<(i32, i32), ListenOverride>> = Mutex::new(BTreeMap::new());
        static CHAT: Mutex<BTreeMap<(i32, i32), ListenOverride>> = Mutex::new(BTreeMap::new());
        static MAX_SLOT: Mutex<i32> = Mutex::new(4);

        unsafe extern "C" fn max_clients() -> i32 {
            *MAX_SLOT.lock().unwrap()
        }
        unsafe extern "C" fn in_game(slot: i32) -> bool {
            (0..*MAX_SLOT.lock().unwrap()).contains(&slot)
        }
        unsafe extern "C" fn fake_client(_: i32) -> bool {
            false
        }
        unsafe extern "C" fn steam_id(slot: i32) -> u64 {
            76561198000000100 + slot as u64
        }
        unsafe extern "C" fn get_voice(r: i32, s: i32) -> ListenOverride {
            VOICE.lock().unwrap().get(&(r, s)).copied().unwrap_or(ListenOverride::Default)
        }
        unsafe extern "C" fn set_voice(r: i32, s: i32, v: ListenOverride) {
            VOICE.lock().unwrap().insert((r, s), v);
        }
        unsafe extern "C" fn get_chat(r: i32, s: i32) -> ListenOverride {
            CHAT.lock().unwrap().get(&(r, s)).copied().unwrap_or(ListenOverride::Default)
        }
        unsafe extern "C" fn set_chat(r: i32, s: i32, v: ListenOverride) {
            CHAT.lock().unwrap().insert((r, s), v);
        }

        VOICE.lock().unwrap().clear();
        CHAT.lock().unwrap().clear();
        *MAX_SLOT.lock().unwrap() = 3;
        // Admin mute already present before devour: outsider 2 muted victim 1 (both voice & chat),
        // and victim 1 muted devourer 0 (voice).
        VOICE.lock().unwrap().insert((2, 1), ListenOverride::Mute);
        CHAT.lock().unwrap().insert((2, 1), ListenOverride::Mute);
        VOICE.lock().unwrap().insert((1, 0), ListenOverride::Mute);

        unsafe {
            s2sdk::__s2sdk_GetMaxClients = Some(max_clients);
            s2sdk::__s2sdk_IsClientInGame = Some(in_game);
            s2sdk::__s2sdk_IsFakeClient = Some(fake_client);
            s2sdk::__s2sdk_GetClientSteamID64 = Some(steam_id);
            s2sdk::__s2sdk_GetClientListening = Some(get_voice);
            s2sdk::__s2sdk_SetClientListening = Some(set_voice);
            s2sdk::__s2sdk_GetClientChatListening = Some(get_chat);
            s2sdk::__s2sdk_SetClientChatListening = Some(set_chat);
        }

        let mut comms = BellyComms::default();
        comms.sync(&[(0, vec![1])]);

        // Admin unmutes outsider 2 <-> victim 1 and victim 1 <-> devourer 0 mid-capture.
        VOICE.lock().unwrap().insert((2, 1), ListenOverride::Default);
        CHAT.lock().unwrap().insert((2, 1), ListenOverride::Default);
        VOICE.lock().unwrap().insert((1, 0), ListenOverride::Default);

        // Outsider 3 joins mid-capture -> roster change detected and synced.
        // Also simulate Admin muting (0, 1) mid-capture (which Devour had set to Hear).
        VOICE.lock().unwrap().insert((0, 1), ListenOverride::Mute);
        *MAX_SLOT.lock().unwrap() = 4;
        assert_ne!(BellyComms::current_humans(), Some(comms.last_humans.clone()));
        comms.sync(&[(0, vec![1])]);
        assert_eq!(VOICE.lock().unwrap().get(&(0, 1)).copied(), Some(ListenOverride::Mute));
        assert_eq!(VOICE.lock().unwrap().get(&(1, 3)).copied(), Some(ListenOverride::Mute));
        assert_eq!(VOICE.lock().unwrap().get(&(3, 1)).copied(), Some(ListenOverride::Mute));
        assert_eq!(CHAT.lock().unwrap().get(&(3, 1)).copied(), Some(ListenOverride::Mute));

        // Capture ends: late joiner is restored to Default; admin unmutes remain Default
        // and mid-capture Admin mute on (0, 1) stays Mute.
        comms.clear();
        assert!(comms.is_clean());
        assert_eq!(VOICE.lock().unwrap().get(&(3, 1)).copied(), Some(ListenOverride::Default));
        assert_eq!(CHAT.lock().unwrap().get(&(3, 1)).copied(), Some(ListenOverride::Default));
        assert_eq!(VOICE.lock().unwrap().get(&(2, 1)).copied(), Some(ListenOverride::Default));
        assert_eq!(CHAT.lock().unwrap().get(&(2, 1)).copied(), Some(ListenOverride::Default));
        assert_eq!(VOICE.lock().unwrap().get(&(1, 0)).copied(), Some(ListenOverride::Default));
        assert_eq!(VOICE.lock().unwrap().get(&(0, 1)).copied(), Some(ListenOverride::Mute));
    }

    #[test]
    fn finish_devour_digest_relocates_living_victim_to_fallback_origin() {
        static TELEPORTED: Mutex<Option<(i32, [f32; 3])>> = Mutex::new(None);
        *TELEPORTED.lock().unwrap() = None;

        unsafe extern "C" fn mock_move(_: i32, _: MoveType) {}
        unsafe extern "C" fn mock_vel(_: i32, _: &Vec3) {}
        unsafe extern "C" fn mock_tp(h: i32, origin: &Vec3, _: &Vec3, _: &Vec3) {
            *TELEPORTED.lock().unwrap() = Some((h, (*origin).into()));
        }
        unsafe extern "C" fn mock_footsteps(_: i32, _: bool) -> bool {
            true
        }

        crate::runtime::tests::with_feedback_scene(|runtime, _take_chat| {
            unsafe {
                s2sdk::__s2sdk_SetEntityMoveType = Some(mock_move);
                s2sdk::__s2sdk_SetEntityAbsVelocity = Some(mock_vel);
                s2sdk::__s2sdk_TeleportEntity = Some(mock_tp);
                native::__imomoe_native_base_SetPlayerFootstepsSuppressed = Some(mock_footsteps);
            }

            let round = runtime.controller.generation();
            let mut tracker = PlayerTracker::default();
            let devourer = test_task(&mut tracker, round, 0, 199);
            let victim = test_task(&mut tracker, round, 2, 200);
            let action = DigestAction {
                devourer,
                victim,
                weapon: -1,
                heal_on_kill: 0,
                heal_cap_hp: 100,
                fallback_origin_bits: [12.0f32.to_bits(), 34.0f32.to_bits(), 56.0f32.to_bits()],
                saved_move_type: MoveType::Walk,
            };
            runtime.finish_devour_digest(action);
            assert_eq!(*TELEPORTED.lock().unwrap(), Some((200, [12.0, 34.0, 56.0])));
        });
    }
}
