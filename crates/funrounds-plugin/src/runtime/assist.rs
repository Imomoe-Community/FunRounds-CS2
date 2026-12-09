// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::Runtime;
use crate::{
    RUNTIME, callbacks_active,
    capability::{Probe, imports},
    contain_failure,
    effects::Effect,
    fault::{Fault, Mechanism},
    game::{FrozenView, LivePlayer, live_entity_pointer},
    imomoe_native_base as native, parameters, s2sdk,
};
use funrounds_core::v2::{
    AssistHiddenTargets, AssistSmokePolicy, LosAutoDischargeScope, LosAutoDischargeSettings, LosAutoDischargeSource, ViewMagnetActivation,
    ViewMagnetCameraSync, ViewMagnetKind, ViewMagnetSettings, ViewMagnetTargetPart,
};
use plugify::{Str, Vec3};
use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
};

const ASSIST_APPLY_ANGLES: u32 = 1 << 0;
const ASSIST_MOVEMENT_FIX: u32 = 1 << 1;
const ASSIST_APPLY_BUTTONS: u32 = 1 << 2;

const IN_ATTACK: u64 = 1 << 0;
const IN_DUCK: u64 = 1 << 2;
const IN_USE: u64 = 1 << 5;
const IN_ATTACK2: u64 = 1 << 11;
const IN_RELOAD: u64 = 1 << 13;

const FL_ONGROUND: i32 = 1 << 0;
const MAX_RAYS_PER_TICK: u32 = 40;
const TICK_DT: f32 = 1.0 / 64.0;
const AUTO_SCOPE_COOLDOWN_TICKS: i32 = 2;

const WEAPON: &str = "CBasePlayerWeapon";
const CLIP: &str = "m_iClip1";
const NEXT_PRIMARY_ATTACK: &str = "m_nNextPrimaryAttackTick";

const CS_WEAPON: &str = "CCSWeaponBase";
const IN_RELOAD_FIELD: &str = "m_bInReload";
const POSTPONE_FIRE_READY: &str = "m_nPostponeFireReadyTicks";

const WEAPON_VDATA: &str = "CCSWeaponBaseVData";
const WEAPON_TYPE: &str = "m_WeaponType";
const IS_FULL_AUTO: &str = "m_bIsFullAuto";

const CS_PAWN: &str = "CCSPlayerPawn";
const IS_SCOPED: &str = "m_bIsScoped";
const GUNGAME_IMMUNITY: &str = "m_bGunGameImmunity";
const SHOTS_FIRED: &str = "m_iShotsFired";
const WAIT_FOR_NO_ATTACK: &str = "m_bWaitForNoAttack";
const AIM_PUNCH_SERVICES: &str = "m_pAimPunchServices";

const BASE_CONTROLLER: &str = "CBasePlayerController";
const TICK_BASE: &str = "m_nTickBase";

const AIM_PUNCH_CLASS: &str = "CCSPlayer_AimPunchServices";
const PREDICTABLE_TICK: &str = "m_predictableBaseTick";
const PREDICTABLE_INTERP: &str = "m_predictableBaseTickInterpAmount";
const PREDICTABLE_ANGLE: &str = "m_predictableBaseAngle";
const PREDICTABLE_VEL: &str = "m_predictableBaseAngleVel";
const UNPREDICTABLE_TICK: &str = "m_unpredictableBaseTick";
const UNPREDICTABLE_ANGLE: &str = "m_unpredictableBaseAngle";

pub(super) fn probe_command_assist(reasons: &mut Vec<String>) -> bool {
    let mut probe = crate::game::bot_takeover_probe();
    imports!(probe;
        __s2sdk_GetClientTeam, __s2sdk_GetClientFlags, __s2sdk_GetClientAbsOrigin,
        __s2sdk_GetClientEyePosition, __s2sdk_GetClientActiveWeapon, __s2sdk_GetEntityOwner,
        __s2sdk_GetEntityAbsOrigin, __s2sdk_GetWeaponVData, __s2sdk_ScriptLookupAttachment,
        __s2sdk_GetEntityAttachmentOrigin, __s2sdk_GetGameTickCount, __s2sdk_GetGameTime,
        __s2sdk_GetEntSchemaFloat2, __s2sdk_GetEntSchemaVector3D2,
    );
    probe.include(parameters::convar_probe(["mp_teammates_are_enemies"]));
    probe.schema(CS_PAWN, IS_SCOPED);
    probe.schema(CS_PAWN, GUNGAME_IMMUNITY);
    probe.schema(CS_PAWN, SHOTS_FIRED);
    probe.schema(CS_PAWN, WAIT_FOR_NO_ATTACK);
    probe.schema(CS_PAWN, AIM_PUNCH_SERVICES);
    probe.schema(BASE_CONTROLLER, TICK_BASE);
    probe.schema(AIM_PUNCH_CLASS, PREDICTABLE_TICK);
    probe.schema(AIM_PUNCH_CLASS, PREDICTABLE_INTERP);
    probe.schema(AIM_PUNCH_CLASS, PREDICTABLE_ANGLE);
    probe.schema(AIM_PUNCH_CLASS, PREDICTABLE_VEL);
    probe.schema(AIM_PUNCH_CLASS, UNPREDICTABLE_TICK);
    probe.schema(AIM_PUNCH_CLASS, UNPREDICTABLE_ANGLE);
    probe.schema(WEAPON, CLIP);
    probe.schema(WEAPON, NEXT_PRIMARY_ATTACK);
    probe.schema(CS_WEAPON, IN_RELOAD_FIELD);
    probe.schema(CS_WEAPON, POSTPONE_FIRE_READY);
    probe.schema(WEAPON_VDATA, WEAPON_TYPE);
    probe.schema(WEAPON_VDATA, IS_FULL_AUTO);

    let assist_support = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_HasCommandAssistSupport).read() };
    let set_assist = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_SetCommandAssistCallback).read() };
    let trace_support = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_HasEyeTargetTraceSupport).read() };
    let trace_eye = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_TraceEyeTarget).read() };
    let snap_angles = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_SnapPlayerViewAngles).read() };

    probe.require(assist_support.is_some(), "import:HasCommandAssistSupport");
    probe.require(set_assist.is_some(), "import:SetCommandAssistCallback");
    probe.require(trace_support.is_some(), "import:HasEyeTargetTraceSupport");
    probe.require(trace_eye.is_some(), "import:TraceEyeTarget");
    probe.require(snap_angles.is_some(), "import:SnapPlayerViewAngles");
    if let Some(check) = assist_support {
        probe.require(unsafe { check() }, "native:CommandAssist");
    }
    if let Some(check) = trace_support {
        probe.require(unsafe { check() }, "native:EyeTargetTrace");
    }
    probe.record("command_assist", reasons)
}

pub(super) fn probe_smoke_los(reasons: &mut Vec<String>) -> bool {
    let mut probe = Probe::default();
    let smoke_support = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_HasSmokeLineOfSightSupport).read() };
    let smoke_check = unsafe { std::ptr::addr_of!(native::__imomoe_native_base_IsLineBlockedBySmoke).read() };
    probe.require(smoke_support.is_some(), "import:HasSmokeLineOfSightSupport");
    probe.require(smoke_check.is_some(), "import:IsLineBlockedBySmoke");
    if let Some(check) = smoke_support {
        probe.require(unsafe { check() }, "native:SmokeLineOfSight");
    }
    probe.record("smoke_line_of_sight", reasons)
}

#[derive(Default, PartialEq, Eq)]
enum Hook {
    #[default]
    Off,
    Active,
    Cleanup,
}

impl Hook {
    fn apply(&mut self, enabled: bool) -> Result<(), Fault> {
        self.apply_with(enabled, |enabled| {
            unsafe { native::__imomoe_native_base_SetCommandAssistCallback }.is_some_and(|set| unsafe { set(enabled, on_command_assist) })
        })
    }

    fn apply_with(&mut self, enabled: bool, mut set: impl FnMut(bool) -> bool) -> Result<(), Fault> {
        let unconfirmed = || Fault::global("native command assist callback cleanup is unconfirmed");
        if *self == Self::Cleanup {
            if !set(false) {
                return Err(unconfirmed());
            }
            *self = Self::Off;
        }
        if enabled == (*self == Self::Active) {
            return Ok(());
        }
        *self = Self::Cleanup;
        if set(enabled) {
            *self = if enabled { Self::Active } else { Self::Off };
            return Ok(());
        }
        if enabled && set(false) {
            *self = Self::Off;
            return Err(Fault::mechanism(
                Mechanism::CommandAssist,
                "could not activate the native command assist callback",
            ));
        }
        Err(unconfirmed())
    }
}

#[derive(Clone, Copy)]
struct PendingSnap {
    pawn_handle: i32,
    angles: Vec3,
}

#[derive(Default)]
pub(super) struct State {
    hook: Hook,
    command_fault: Option<Fault>,
    budget_tick: i32,
    rays_used_in_tick: u32,
    last_angles: HashMap<i32, (i32, f32, f32)>,
    last_auto_scope_tick: HashMap<i32, i32>,
    pending_snaps: HashMap<i32, PendingSnap>,
}

impl State {
    pub(super) fn cleanup(&mut self) -> Result<(), Fault> {
        self.command_fault = None;
        self.budget_tick = 0;
        self.rays_used_in_tick = 0;
        self.last_angles.clear();
        self.last_auto_scope_tick.clear();
        self.pending_snaps.clear();
        self.hook.apply(false)
    }

    pub(super) fn is_clean(&self) -> bool {
        self.hook == Hook::Off && self.pending_snaps.is_empty()
    }

    pub(super) fn forget_slot(&mut self, slot: i32) {
        self.last_angles.remove(&slot);
        self.last_auto_scope_tick.remove(&slot);
        self.pending_snaps.remove(&slot);
    }

    pub(super) fn discard_map(&mut self) {
        self.command_fault = None;
        self.budget_tick = 0;
        self.rays_used_in_tick = 0;
        self.last_angles.clear();
        self.last_auto_scope_tick.clear();
        self.pending_snaps.clear();
    }

    fn consume_ray(&mut self, tick: i32) -> bool {
        if self.budget_tick != tick {
            self.budget_tick = tick;
            self.rays_used_in_tick = 0;
        }
        if self.rays_used_in_tick >= MAX_RAYS_PER_TICK {
            return false;
        }
        self.rays_used_in_tick += 1;
        true
    }
}

unsafe extern "C" fn on_command_assist(
    pawn: i32,
    raw_buttons: u64,
    suppressed_attack_mask: u64,
    pitch: &mut f32,
    yaw: &mut f32,
    out_inject_buttons: &mut u64,
    out_clear_buttons: &mut u64,
) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        if !callbacks_active() {
            return None;
        }
        let mut guard = RUNTIME.try_lock().ok()?;
        let runtime = guard.as_mut()?;
        runtime.on_game_thread().then(|| {
            runtime.command_assist(
                pawn,
                raw_buttons,
                suppressed_attack_mask,
                pitch,
                yaw,
                out_inject_buttons,
                out_clear_buttons,
            )
        })
    }))
    .unwrap_or_else(|_| {
        contain_failure("command assist callback panic contained");
        None
    })
    .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct AimPunchSnapshot {
    predictable_tick: i32,
    predictable_interp: f32,
    predictable_angle: Vec3,
    predictable_vel: Vec3,
    unpredictable_tick: i32,
    unpredictable_angle: Vec3,
}

fn vec3_finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn vec3_len(v: Vec3) -> f32 {
    (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
}

fn vec3_scale(v: Vec3, s: f32) -> Vec3 {
    Vec3::new(v.x * s, v.y * s, v.z * s)
}

fn vec3_add(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn vel_at(base_vel: Vec3, t_sec: f32) -> Vec3 {
    let scaled = vec3_scale(base_vel, (-4.5 * t_sec).exp());
    if vec3_len(scaled) < 0.03125 { Vec3::default() } else { scaled }
}

fn eval_aim_punch_component(base_tick: i32, base_interp: f32, base_angle: Vec3, base_vel: Vec3, current_tick: i32) -> Vec3 {
    if !base_interp.is_finite() || !vec3_finite(base_angle) || !vec3_finite(base_vel) {
        return Vec3::default();
    }
    let dt_ticks = (current_tick as f32 - (base_tick as f32 + base_interp)).max(0.0);
    let steps_f = dt_ticks * 2.0;
    let whole_steps = (steps_f.floor() as usize).min(128);
    let decay = (-0.0625_f32).exp();
    let has_vel = base_vel.x != 0.0 || base_vel.y != 0.0 || base_vel.z != 0.0;

    let mut ang = base_angle;
    for k in 1..=whole_steps {
        ang = vec3_scale(ang, decay);
        let len = vec3_len(ang);
        ang = if len > 0.140625 {
            vec3_scale(ang, 1.0 - 0.140625 / len)
        } else {
            Vec3::default()
        };
        if has_vel {
            let v0 = vel_at(base_vel, (k - 1) as f32 / 128.0);
            let v1 = vel_at(base_vel, k as f32 / 128.0);
            ang = vec3_add(ang, vec3_scale(vec3_add(v0, v1), 0.00390625));
        }
    }
    if steps_f > 128.0 {
        ang = vec3_scale(ang, decay.powf(steps_f - 128.0));
    }
    ang = Vec3::new(ang.x.clamp(-89.0, 89.0), ang.y.clamp(-89.0, 89.0), ang.z.clamp(-89.0, 89.0));
    if vec3_len(ang) < 0.03125 {
        return Vec3::default();
    }
    vec3_scale(ang, 2.0)
}

fn eval_scaled_aim_punch(snap: AimPunchSnapshot, current_tick: i32) -> Vec3 {
    let pred = eval_aim_punch_component(
        snap.predictable_tick,
        snap.predictable_interp,
        snap.predictable_angle,
        snap.predictable_vel,
        current_tick,
    );
    let unpred = eval_aim_punch_component(snap.unpredictable_tick, 0.0, snap.unpredictable_angle, Vec3::default(), current_tick);
    let sum = vec3_add(pred, unpred);
    if vec3_finite(sum) { sum } else { Vec3::default() }
}

fn read_scaled_aim_punch(pawn_ptr: usize, current_tick: i32) -> Vec3 {
    let service = s2sdk::GetEntSchema2(pawn_ptr, &Str::from_str(CS_PAWN), &Str::from_str(AIM_PUNCH_SERVICES), 0) as usize;
    if service == 0 {
        return Vec3::default();
    }
    let class = Str::from_str(AIM_PUNCH_CLASS);
    let snap = AimPunchSnapshot {
        predictable_tick: s2sdk::GetEntSchema2(service, &class, &Str::from_str(PREDICTABLE_TICK), 0) as i32,
        predictable_interp: s2sdk::GetEntSchemaFloat2(service, &class, &Str::from_str(PREDICTABLE_INTERP), 0) as f32,
        predictable_angle: s2sdk::GetEntSchemaVector3D2(service, &class, &Str::from_str(PREDICTABLE_ANGLE), 0),
        predictable_vel: s2sdk::GetEntSchemaVector3D2(service, &class, &Str::from_str(PREDICTABLE_VEL), 0),
        unpredictable_tick: s2sdk::GetEntSchema2(service, &class, &Str::from_str(UNPREDICTABLE_TICK), 0) as i32,
        unpredictable_angle: s2sdk::GetEntSchemaVector3D2(service, &class, &Str::from_str(UNPREDICTABLE_ANGLE), 0),
    };
    eval_scaled_aim_punch(snap, current_tick)
}

fn normalize_angle_deg(angle: f32) -> f32 {
    if !angle.is_finite() {
        return 0.0;
    }
    let mut a = (angle + 180.0).rem_euclid(360.0) - 180.0;
    if a <= -180.0 {
        a += 360.0;
    }
    a
}

fn clamp_pitch_deg(pitch: f32) -> f32 {
    if pitch.is_finite() { pitch.clamp(-89.0, 89.0) } else { 0.0 }
}

fn angles_to_target(eye: Vec3, target: Vec3) -> Option<(f32, f32)> {
    if !vec3_finite(eye) || !vec3_finite(target) {
        return None;
    }
    let dx = target.x - eye.x;
    let dy = target.y - eye.y;
    let dz = target.z - eye.z;
    let horiz = (dx * dx + dy * dy).sqrt();
    let dist = (dx * dx + dy * dy + dz * dz).sqrt();
    if !dist.is_finite() || dist < 1e-3 {
        return None;
    }
    let pitch = clamp_pitch_deg((-dz.atan2(horiz)).to_degrees());
    let yaw = normalize_angle_deg(dy.atan2(dx).to_degrees());
    Some((pitch, yaw))
}

fn angle_forward(pitch: f32, yaw: f32) -> Vec3 {
    let (sp, cp) = clamp_pitch_deg(pitch).to_radians().sin_cos();
    let (sy, cy) = normalize_angle_deg(yaw).to_radians().sin_cos();
    Vec3::new(cp * cy, cp * sy, -sp)
}

fn angular_distance_deg(from: (f32, f32), to: (f32, f32)) -> f32 {
    let a = angle_forward(from.0, from.1);
    let b = angle_forward(to.0, to.1);
    let dot = (a.x * b.x + a.y * b.y + a.z * b.z).clamp(-1.0, 1.0);
    dot.acos().to_degrees()
}

fn step_angles_toward(current: (f32, f32), desired: (f32, f32), max_turn_deg_per_second: Option<f32>, dt: f32) -> (f32, f32) {
    let cp = clamp_pitch_deg(current.0);
    let cy = normalize_angle_deg(current.1);
    let dp = clamp_pitch_deg(desired.0) - cp;
    let dy = normalize_angle_deg(desired.1 - cy);
    let dist = dp.hypot(dy);
    let scale = match max_turn_deg_per_second {
        Some(rate) if rate.is_finite() && rate > 0.0 && dt.is_finite() && dt > 0.0 && dist > rate * dt => (rate * dt) / dist,
        _ => 1.0,
    };
    (clamp_pitch_deg(cp + dp * scale), normalize_angle_deg(cy + dy * scale))
}

fn apply_recoil_compensation(desired: (f32, f32), scaled_punch: Vec3, enabled: bool, recoil_impulse_scale: Option<f32>) -> (f32, f32) {
    if !enabled || recoil_impulse_scale == Some(0.0) || !vec3_finite(scaled_punch) {
        return (clamp_pitch_deg(desired.0), normalize_angle_deg(desired.1));
    }
    (
        clamp_pitch_deg(desired.0 - scaled_punch.x),
        normalize_angle_deg(desired.1 - scaled_punch.y),
    )
}

fn cone_angular_distance_deg(
    raw_angles: (f32, f32),
    desired: (f32, f32),
    scaled_punch: Vec3,
    vm: &ViewMagnetSettings,
    recoil_impulse_scale: Option<f32>,
) -> f32 {
    let raw_ang = angular_distance_deg(raw_angles, desired);
    if vm.camera_sync == ViewMagnetCameraSync::Snap && vm.recoil_compensation && recoil_impulse_scale != Some(0.0) && vec3_finite(scaled_punch) {
        let effective = (
            clamp_pitch_deg(raw_angles.0 + scaled_punch.x),
            normalize_angle_deg(raw_angles.1 + scaled_punch.y),
        );
        return raw_ang.min(angular_distance_deg(effective, desired));
    }
    raw_ang
}

fn resolve_part_point(part: ViewMagnetTargetPart, attachment: Option<Vec3>, origin: Vec3, eye: Vec3) -> Vec3 {
    if let Some(pos) = attachment
        && vec3_finite(pos)
    {
        let dx = pos.x - origin.x;
        let dy = pos.y - origin.y;
        let z_min = origin.z.min(eye.z) - 8.0;
        let z_max = origin.z.max(eye.z) + 24.0;
        if dx * dx + dy * dy <= 64.0 * 64.0 && pos.z >= z_min && pos.z <= z_max {
            return pos;
        }
    }
    match part {
        ViewMagnetTargetPart::Head => Vec3::new(eye.x, eye.y, eye.z - 2.0),
        ViewMagnetTargetPart::Chest => Vec3::new(origin.x, origin.y, origin.z + 0.68 * (eye.z - origin.z)),
    }
}

fn target_aim_point(part: ViewMagnetTargetPart, pawn_handle: i32, origin: Vec3, eye: Vec3) -> Vec3 {
    let attachment_name = match part {
        ViewMagnetTargetPart::Head => "head_0",
        ViewMagnetTargetPart::Chest => "spine_2",
    };
    let index = s2sdk::ScriptLookupAttachment(pawn_handle, &Str::from_str(attachment_name));
    let attachment = (index > 0).then(|| s2sdk::GetEntityAttachmentOrigin(pawn_handle, index));
    resolve_part_point(part, attachment, origin, eye)
}

#[derive(Clone, Copy)]
struct DischargeInput {
    settings: LosAutoDischargeSettings,
    is_scoped_weapon: bool,
    is_scoped: bool,
    no_scope_active: bool,
    attack2_suppressed: bool,
    auto_scope_ready: bool,
    is_full_auto: bool,
    wait_for_no_attack: bool,
    shots_fired: i32,
    current_tick: i32,
    next_primary_tick: i32,
    postpone_fire_ready_tick: i32,
    grounded: bool,
    movement_blocked: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DischargeDecision {
    inject: u64,
    clear: u64,
    triggered_auto_scope: bool,
}

fn decide_discharge_buttons(input: DischargeInput) -> DischargeDecision {
    let mut decision = DischargeDecision::default();
    if input.settings.grounded_crouch && input.grounded && !input.movement_blocked {
        decision.inject |= IN_DUCK;
    }

    // CS2 blocks TryPrimaryAttack while m_bWaitForNoAttack is set (e.g. Deploy)
    // and only clears it after a tick with zero attack buttons.
    if input.wait_for_no_attack {
        decision.clear |= IN_ATTACK;
        return decision;
    }

    if input.is_scoped_weapon && !input.is_scoped {
        match input.settings.scope {
            LosAutoDischargeScope::Native => {}
            LosAutoDischargeScope::Require => return decision,
            LosAutoDischargeScope::AutoScope => {
                if !input.no_scope_active && !input.attack2_suppressed && input.auto_scope_ready {
                    decision.inject |= IN_ATTACK2;
                    decision.triggered_auto_scope = true;
                }
                return decision;
            }
        }
    }

    let r8_cocking =
        input.postpone_fire_ready_tick > 0 && input.postpone_fire_ready_tick < i32::MAX && input.postpone_fire_ready_tick >= input.current_tick - 2;

    if input.is_full_auto {
        if input.shots_fired > 0 || input.current_tick >= input.next_primary_tick {
            decision.inject |= IN_ATTACK;
        }
    } else if input.shots_fired >= 1 {
        decision.clear |= IN_ATTACK;
    } else if r8_cocking || input.current_tick >= input.next_primary_tick {
        decision.inject |= IN_ATTACK;
    }
    decision
}

struct LockedTarget {
    point: Vec3,
    dist_sq: f32,
    protected: bool,
    fully_invisible_ghost: bool,
    smoke_checked_block: bool,
}

impl Runtime {
    pub(super) fn refresh_assist_capabilities(&mut self) {
        if self.faults.awaiting_assist_support() && probe_command_assist(&mut Vec::new()) {
            self.faults.enable_assist();
            self.capability_reasons
                .retain(|reason| !reason.starts_with("view_magnet:") && !reason.starts_with("los_auto_discharge:"));
            self.publish_capabilities();
        }
        if self.faults.awaiting_smoke_los_support() && probe_smoke_los(&mut Vec::new()) {
            self.faults.enable_smoke_line_of_sight();
            self.capability_reasons.retain(|reason| !reason.starts_with("smoke_line_of_sight:"));
            self.publish_capabilities();
        }
    }

    fn assist_enabled(&self) -> bool {
        let caps = self.faults.capabilities();
        self.classic_enabled()
            && super::active_combat_phase(self.controller.phase())
            && ((caps.view_magnet && self.demands("view_magnet")) || (caps.los_auto_discharge && self.demands("los_auto_discharge")))
    }

    pub(super) fn sync_assist_hook(&mut self) -> Result<(), Fault> {
        self.assist.hook.apply(self.assist_enabled())
    }

    pub(super) fn update_assist(&mut self) -> Result<(), Fault> {
        if let Some(fault) = self.assist.command_fault.take() {
            return Err(fault);
        }
        if !self.assist_enabled() {
            return self.assist.cleanup();
        }
        self.sync_assist_hook()?;
        let snaps = std::mem::take(&mut self.assist.pending_snaps);
        for (slot, snap) in snaps {
            if LivePlayer::resolve(slot).is_some_and(|player| player.pawn_handle == snap.pawn_handle)
                && !self.devour.is_victim_slot(slot)
                && FrozenView::active(snap.pawn_handle) != Some(true)
            {
                let _ = native::SnapPlayerViewAngles(snap.pawn_handle, &snap.angles);
            }
        }
        Ok(())
    }

    #[expect(clippy::too_many_arguments)]
    fn command_assist(
        &mut self,
        pawn: i32,
        raw_buttons: u64,
        suppressed_attack_mask: u64,
        pitch: &mut f32,
        yaw: &mut f32,
        out_inject_buttons: &mut u64,
        out_clear_buttons: &mut u64,
    ) -> u32 {
        if self.assist.hook != Hook::Active || !self.assist_enabled() || self.assist.command_fault.is_some() {
            return 0;
        }
        let Some(pawn_ptr) = live_entity_pointer(pawn) else {
            return 0;
        };
        let controller = s2sdk::GetEntSchemaEnt2(pawn_ptr, &Str::from_str("CBasePlayerPawn"), &Str::from_str("m_hController"), 0);
        let Some(&slot) = self.controllers.iter().find_map(|(slot, handle)| (*handle == controller).then_some(slot)) else {
            return 0;
        };
        let Some(player) = LivePlayer::resolve(slot).filter(|p| (p.pawn_handle, p.controller_handle) == (pawn, controller)) else {
            return 0;
        };
        let team = s2sdk::GetClientTeam(slot) as i32;
        if !matches!(team, 2 | 3) {
            return 0;
        }
        let Some(state) = self.player_state(player).cloned() else {
            self.assist.forget_slot(slot);
            return 0;
        };
        let caps = self.faults.capabilities();
        let view_magnet = state.mechanisms.view_magnet.filter(|_| caps.view_magnet);
        let los_auto = state.mechanisms.los_auto_discharge.filter(|_| caps.los_auto_discharge);
        if view_magnet.is_none() && los_auto.is_none() {
            self.assist.forget_slot(slot);
            return 0;
        }

        let now = s2sdk::GetGameTime();
        let server_tick = s2sdk::GetGameTickCount();
        if !now.is_finite() || server_tick < 0 {
            return 0;
        }
        let cmd_tick = live_entity_pointer(controller)
            .map(|ptr| s2sdk::GetEntSchema2(ptr, &Str::from_str(BASE_CONTROLLER), &Str::from_str(TICK_BASE), 0) as i32)
            .filter(|&t| t > 0)
            .unwrap_or(server_tick);
        if self.devour.is_victim_slot(slot)
            || crate::custom_hud::has_hud_capture(slot)
            || FrozenView::active(pawn) == Some(true)
            || self.effects.get(&slot).is_some_and(|effect| effect.assist_blocked(now))
        {
            self.assist.forget_slot(slot);
            return 0;
        }
        if (raw_buttons & (IN_RELOAD | IN_USE)) != 0 {
            self.assist.last_angles.remove(&slot);
            return 0;
        }

        let weapon = s2sdk::GetClientActiveWeapon(slot);
        let Some(weapon_ptr) = live_entity_pointer(weapon).filter(|_| s2sdk::GetEntityOwner(weapon) == pawn) else {
            self.assist.last_angles.remove(&slot);
            return 0;
        };
        let vdata = s2sdk::GetWeaponVData(weapon);
        if vdata == 0 {
            return 0;
        }
        let weapon_type = s2sdk::GetEntSchema2(vdata, &Str::from_str(WEAPON_VDATA), &Str::from_str(WEAPON_TYPE), 0);
        if !(1..=6).contains(&weapon_type) {
            self.assist.last_angles.remove(&slot);
            return 0;
        }
        let clip = s2sdk::GetEntSchema2(weapon_ptr, &Str::from_str(WEAPON), &Str::from_str(CLIP), 0);
        let reloading = s2sdk::GetEntSchema2(weapon_ptr, &Str::from_str(CS_WEAPON), &Str::from_str(IN_RELOAD_FIELD), 0) != 0;
        if clip <= 0 || reloading {
            self.assist.last_angles.remove(&slot);
            return 0;
        }

        let Ok(ffa) = crate::identification::teammates_are_enemies() else {
            return 0;
        };
        let eye = s2sdk::GetClientEyePosition(slot);
        if !vec3_finite(eye) || !pitch.is_finite() || !yaw.is_finite() {
            return 0;
        }

        let raw_angles = (*pitch, *yaw);
        let punch = read_scaled_aim_punch(pawn_ptr, cmd_tick);
        let mut flags = 0u32;
        let mut locked: Option<LockedTarget> = None;
        let mut los_aim_angles = raw_angles;

        if let Some(vm) = view_magnet.as_ref()
            && (vm.activation == ViewMagnetActivation::WhileEquipped || (raw_buttons & IN_ATTACK) != 0)
        {
            if let Some(found) = self.select_view_magnet_target(
                slot,
                pawn,
                team,
                ffa,
                eye,
                raw_angles,
                punch,
                state.modifiers.recoil_impulse_scale,
                now,
                server_tick,
                vm,
                caps.smoke_line_of_sight,
            ) {
                if let Some(desired) = angles_to_target(eye, found.point) {
                    let seed = self
                        .assist
                        .last_angles
                        .get(&slot)
                        .and_then(|&(prev_tick, prev_p, prev_y)| ((cmd_tick - prev_tick).abs() <= 2).then_some((prev_p, prev_y)))
                        .unwrap_or(raw_angles);
                    let (aim_p, aim_y) = step_angles_toward(seed, desired, vm.max_turn_deg_per_second, TICK_DT);
                    self.assist.last_angles.insert(slot, (cmd_tick, aim_p, aim_y));
                    los_aim_angles = (aim_p, aim_y);
                    let (next_p, next_y) =
                        apply_recoil_compensation((aim_p, aim_y), punch, vm.recoil_compensation, state.modifiers.recoil_impulse_scale);
                    *pitch = next_p;
                    *yaw = next_y;
                    flags |= ASSIST_APPLY_ANGLES;
                    if vm.movement_fix {
                        flags |= ASSIST_MOVEMENT_FIX;
                    }
                    if vm.camera_sync == ViewMagnetCameraSync::Snap {
                        self.assist.pending_snaps.insert(
                            slot,
                            PendingSnap {
                                pawn_handle: pawn,
                                angles: Vec3::new(next_p, next_y, 0.0),
                            },
                        );
                    }
                }
                locked = Some(found);
            } else {
                self.assist.last_angles.remove(&slot);
            }
        } else {
            self.assist.last_angles.remove(&slot);
        }

        if let Some(lad) = los_auto
            && (suppressed_attack_mask & IN_ATTACK) == 0
            && (raw_buttons & IN_ATTACK) == 0
            && state.mechanisms.weapon_charge.is_none()
            && !self.weapon_charge.owns_weapon(weapon)
        {
            let target_visible = self.check_los_discharge_target(
                slot,
                pawn,
                team,
                ffa,
                eye,
                los_aim_angles,
                now,
                server_tick,
                &lad,
                locked.as_ref(),
                caps.smoke_line_of_sight,
            );
            if target_visible {
                let is_full_auto = s2sdk::GetEntSchema2(vdata, &Str::from_str(WEAPON_VDATA), &Str::from_str(IS_FULL_AUTO), 0) != 0;
                let wait_for_no_attack = s2sdk::GetEntSchema2(pawn_ptr, &Str::from_str(CS_PAWN), &Str::from_str(WAIT_FOR_NO_ATTACK), 0) != 0;
                let shots_fired = s2sdk::GetEntSchema2(pawn_ptr, &Str::from_str(CS_PAWN), &Str::from_str(SHOTS_FIRED), 0) as i32;
                let is_scoped = s2sdk::GetEntSchema2(pawn_ptr, &Str::from_str(CS_PAWN), &Str::from_str(IS_SCOPED), 0) != 0;
                let next_primary_tick = s2sdk::GetEntSchema2(weapon_ptr, &Str::from_str(WEAPON), &Str::from_str(NEXT_PRIMARY_ATTACK), 0) as i32;
                let postpone_ready = s2sdk::GetEntSchema2(weapon_ptr, &Str::from_str(CS_WEAPON), &Str::from_str(POSTPONE_FIRE_READY), 0) as i32;
                let is_scoped_weapon = crate::effects::is_scoped_weapon(s2sdk::GetEntityClassname(weapon).as_str());
                let auto_scope_ready = self
                    .assist
                    .last_auto_scope_tick
                    .get(&slot)
                    .is_none_or(|&prev| cmd_tick - prev >= AUTO_SCOPE_COOLDOWN_TICKS);
                let decision = decide_discharge_buttons(DischargeInput {
                    settings: lad,
                    is_scoped_weapon,
                    is_scoped,
                    no_scope_active: state.mechanisms.no_scope.is_some(),
                    attack2_suppressed: (suppressed_attack_mask & IN_ATTACK2) != 0,
                    auto_scope_ready,
                    is_full_auto,
                    wait_for_no_attack,
                    shots_fired,
                    current_tick: cmd_tick,
                    next_primary_tick,
                    postpone_fire_ready_tick: postpone_ready,
                    grounded: (s2sdk::GetClientFlags(slot) & FL_ONGROUND) != 0,
                    movement_blocked: self.effects.get(&slot).is_some_and(Effect::movement_blocked),
                });
                if decision.triggered_auto_scope {
                    self.assist.last_auto_scope_tick.insert(slot, cmd_tick);
                }
                if decision.inject != 0 || decision.clear != 0 {
                    *out_inject_buttons = decision.inject;
                    *out_clear_buttons = decision.clear;
                    flags |= ASSIST_APPLY_BUTTONS;
                }
            }
        }

        flags
    }

    fn combat_target_protected(&self, target: LivePlayer, now: f32) -> bool {
        let Some(task) = self.combat_task(target) else {
            return false;
        };
        if self
            .combat
            .lives
            .get(&target.slot)
            .is_some_and(|(expected, life)| *expected == task && life.protected(now))
        {
            return true;
        }
        live_entity_pointer(target.pawn_handle)
            .is_some_and(|ptr| s2sdk::GetEntSchema2(ptr, &Str::from_str(CS_PAWN), &Str::from_str(GUNGAME_IMMUNITY), 0) != 0)
    }

    #[expect(clippy::too_many_arguments)]
    fn select_view_magnet_target(
        &mut self,
        shooter_slot: i32,
        shooter_pawn: i32,
        shooter_team: i32,
        ffa: bool,
        eye: Vec3,
        raw_angles: (f32, f32),
        scaled_punch: Vec3,
        recoil_impulse_scale: Option<f32>,
        now: f32,
        tick: i32,
        vm: &ViewMagnetSettings,
        smoke_supported: bool,
    ) -> Option<LockedTarget> {
        if vm.smoke == AssistSmokePolicy::Block && !smoke_supported {
            return None;
        }
        let max_dist_sq = vm.max_distance_u * vm.max_distance_u;
        let half_fov = vm.fov_degrees * 0.5;
        let mut candidates: Vec<(f32, f32, LivePlayer, Vec<Vec3>, bool, bool)> = Vec::new();

        for target_slot in 0..s2sdk::GetMaxClients() {
            if target_slot == shooter_slot || self.devour.is_victim_slot(target_slot) {
                continue;
            }
            let Some(target) = LivePlayer::resolve(target_slot).filter(|p| p.pawn_controller() == Some(p.controller_handle)) else {
                continue;
            };
            let target_team = s2sdk::GetClientTeam(target.slot) as i32;
            if !matches!(target_team, 2 | 3) || (!ffa && target_team == shooter_team) {
                continue;
            }
            let ghost = self.effects.get(&target_slot).is_some_and(Effect::is_fully_invisible_ghost);
            if vm.hidden_targets == AssistHiddenTargets::RespectVisibility && ghost {
                continue;
            }
            let protected = self.combat_target_protected(target, now);
            if vm.filter_protected && protected {
                continue;
            }
            let target_origin = s2sdk::GetClientAbsOrigin(target_slot);
            let target_eye = s2sdk::GetClientEyePosition(target_slot);
            if !vec3_finite(target_origin) || !vec3_finite(target_eye) {
                continue;
            }
            let dx = target_eye.x - eye.x;
            let dy = target_eye.y - eye.y;
            let dz = target_eye.z - eye.z;
            let rough_dist_sq = dx * dx + dy * dy + dz * dz;
            if !rough_dist_sq.is_finite() || rough_dist_sq > (vm.max_distance_u + 64.0) * (vm.max_distance_u + 64.0) {
                continue;
            }

            let mut part_points = Vec::with_capacity(vm.target_parts.len());
            let mut best_ang: Option<f32> = None;
            let mut best_dist_sq = f32::MAX;
            for &part in &vm.target_parts {
                let pt = target_aim_point(part, target.pawn_handle, target_origin, target_eye);
                let pdx = pt.x - eye.x;
                let pdy = pt.y - eye.y;
                let pdz = pt.z - eye.z;
                let dist_sq = pdx * pdx + pdy * pdy + pdz * pdz;
                if !dist_sq.is_finite() || dist_sq > max_dist_sq {
                    continue;
                }
                let Some(desired) = angles_to_target(eye, pt) else {
                    continue;
                };
                let ang = cone_angular_distance_deg(raw_angles, desired, scaled_punch, vm, recoil_impulse_scale);
                if vm.kind == ViewMagnetKind::Cone && ang > half_fov {
                    continue;
                }
                best_ang = Some(best_ang.map_or(ang, |prev| prev.min(ang)));
                best_dist_sq = best_dist_sq.min(dist_sq);
                part_points.push(pt);
            }
            if let Some(ang) = best_ang {
                candidates.push((ang, best_dist_sq, target, part_points, protected, ghost));
            }
        }

        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));

        for (_, _, target, part_points, protected, ghost) in candidates {
            for point in part_points {
                if !self.assist.consume_ray(tick) {
                    return None;
                }
                let mut hit_handle = -1;
                let mut hit_group = 0;
                let mut fraction = 1.0;
                if !native::TraceEyeTarget(shooter_pawn, &eye, &point, &mut hit_handle, &mut hit_group, &mut fraction) {
                    continue;
                }
                if hit_handle != target.pawn_handle {
                    continue;
                }
                if vm.smoke == AssistSmokePolicy::Block && native::IsLineBlockedBySmoke(&eye, &point) {
                    continue;
                }
                let dx = point.x - eye.x;
                let dy = point.y - eye.y;
                let dz = point.z - eye.z;
                return Some(LockedTarget {
                    point,
                    dist_sq: dx * dx + dy * dy + dz * dz,
                    protected,
                    fully_invisible_ghost: ghost,
                    smoke_checked_block: vm.smoke == AssistSmokePolicy::Block,
                });
            }
        }
        None
    }

    #[expect(clippy::too_many_arguments)]
    fn check_los_discharge_target(
        &mut self,
        shooter_slot: i32,
        shooter_pawn: i32,
        shooter_team: i32,
        ffa: bool,
        eye: Vec3,
        aim_angles: (f32, f32),
        now: f32,
        tick: i32,
        lad: &LosAutoDischargeSettings,
        locked: Option<&LockedTarget>,
        smoke_supported: bool,
    ) -> bool {
        if lad.smoke == AssistSmokePolicy::Block && !smoke_supported {
            return false;
        }
        match lad.source {
            LosAutoDischargeSource::Assisted => {
                let Some(locked) = locked else {
                    return false;
                };
                if locked.dist_sq > lad.max_distance_u * lad.max_distance_u {
                    return false;
                }
                if lad.filter_protected && locked.protected {
                    return false;
                }
                if lad.hidden_targets == AssistHiddenTargets::RespectVisibility && locked.fully_invisible_ghost {
                    return false;
                }
                if lad.smoke == AssistSmokePolicy::Block && !locked.smoke_checked_block && native::IsLineBlockedBySmoke(&eye, &locked.point) {
                    return false;
                }
                true
            }
            LosAutoDischargeSource::Crosshair => {
                if !self.assist.consume_ray(tick) {
                    return false;
                }
                let dir = angle_forward(aim_angles.0, aim_angles.1);
                let end = Vec3::new(
                    eye.x + dir.x * lad.max_distance_u,
                    eye.y + dir.y * lad.max_distance_u,
                    eye.z + dir.z * lad.max_distance_u,
                );
                let mut hit_handle = -1;
                let mut hit_group = 0;
                let mut fraction = 1.0;
                if !native::TraceEyeTarget(shooter_pawn, &eye, &end, &mut hit_handle, &mut hit_group, &mut fraction) {
                    return false;
                }
                let Some(target) = LivePlayer::resolve_pawn_owner(hit_handle) else {
                    return false;
                };
                if target.slot == shooter_slot || self.devour.is_victim_slot(target.slot) {
                    return false;
                }
                let target_team = s2sdk::GetClientTeam(target.slot) as i32;
                if !matches!(target_team, 2 | 3) || (!ffa && target_team == shooter_team) {
                    return false;
                }
                if lad.hidden_targets == AssistHiddenTargets::RespectVisibility
                    && self.effects.get(&target.slot).is_some_and(Effect::is_fully_invisible_ghost)
                {
                    return false;
                }
                if lad.filter_protected && self.combat_target_protected(target, now) {
                    return false;
                }
                if lad.smoke == AssistSmokePolicy::Block {
                    let frac = fraction.clamp(0.0, 1.0);
                    let hit_pos = Vec3::new(
                        eye.x + dir.x * lad.max_distance_u * frac,
                        eye.y + dir.y * lad.max_distance_u * frac,
                        eye.z + dir.z * lad.max_distance_u * frac,
                    );
                    if native::IsLineBlockedBySmoke(&eye, &hit_pos) {
                        return false;
                    }
                }
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Scope;

    #[test]
    fn angles_and_angular_distance_handle_cardinals_and_wraparound() {
        let eye = Vec3::new(0.0, 0.0, 64.0);
        let (p, y) = angles_to_target(eye, Vec3::new(100.0, 0.0, 64.0)).unwrap();
        assert!(p.abs() < 1e-4 && y.abs() < 1e-4);

        let (p_up, _) = angles_to_target(eye, Vec3::new(100.0, 0.0, 164.0)).unwrap();
        assert!((p_up + 45.0).abs() < 1e-3);

        let wrap = angular_distance_deg((0.0, 179.0), (0.0, -179.0));
        assert!((wrap - 2.0).abs() < 1e-3);
        assert!(angles_to_target(eye, eye).is_none());
    }

    #[test]
    fn step_angles_toward_supports_instant_and_rate_clamped_turns() {
        let instant = step_angles_toward((0.0, 170.0), (10.0, -170.0), None, TICK_DT);
        assert!((instant.0 - 10.0).abs() < 1e-4);
        assert!((instant.1 + 170.0).abs() < 1e-4);

        // Max 640 deg/s * (1/64) s = 10 deg max per tick across pure yaw delta of 20 deg.
        let clamped = step_angles_toward((0.0, 170.0), (0.0, -170.0), Some(640.0), TICK_DT);
        assert!(clamped.0.abs() < 1e-4);
        assert!((clamped.1 - 180.0).abs() < 1e-3);
    }

    #[test]
    fn aim_punch_eval_and_recoil_compensation_match_cs2_decay_and_scale() {
        let snap = AimPunchSnapshot {
            predictable_tick: 100,
            predictable_interp: 0.0,
            predictable_angle: Vec3::new(-4.0, 0.5, 0.0),
            predictable_vel: Vec3::default(),
            unpredictable_tick: 100,
            unpredictable_angle: Vec3::default(),
        };
        let punch_t0 = eval_scaled_aim_punch(snap, 100);
        assert!((punch_t0.x + 8.0).abs() < 1e-4);
        assert!((punch_t0.y - 1.0).abs() < 1e-4);

        let punch_later = eval_scaled_aim_punch(snap, 102);
        assert!(punch_later.x.abs() < punch_t0.x.abs() && punch_later.x < 0.0);
        assert_eq!(eval_scaled_aim_punch(snap, 130), Vec3::default());

        let small = AimPunchSnapshot {
            predictable_angle: Vec3::new(-0.02, 0.0, 0.0),
            ..snap
        };
        assert_eq!(eval_scaled_aim_punch(small, 100), Vec3::default());

        let comp = apply_recoil_compensation((0.0, 10.0), punch_t0, true, None);
        assert!((comp.0 - 8.0).abs() < 1e-4);
        assert!((comp.1 - 9.0).abs() < 1e-4);
        assert_eq!(apply_recoil_compensation((0.0, 10.0), punch_t0, true, Some(0.0)), (0.0, 10.0));
        assert_eq!(apply_recoil_compensation((0.0, 10.0), punch_t0, false, None), (0.0, 10.0));
    }

    #[test]
    fn resolve_part_point_validates_attachment_bounds_and_fallbacks() {
        let origin = Vec3::new(100.0, 200.0, 0.0);
        let eye = Vec3::new(100.0, 200.0, 64.0);
        let good = Vec3::new(104.0, 198.0, 63.0);
        assert_eq!(resolve_part_point(ViewMagnetTargetPart::Head, Some(good), origin, eye), good);

        let bogus = Vec3::new(5000.0, 5000.0, 0.0);
        assert_eq!(
            resolve_part_point(ViewMagnetTargetPart::Head, Some(bogus), origin, eye),
            Vec3::new(100.0, 200.0, 62.0)
        );
        let chest = resolve_part_point(ViewMagnetTargetPart::Chest, None, origin, eye);
        assert!((chest.z - 43.52).abs() < 1e-3);
    }

    #[test]
    fn discharge_planner_handles_full_auto_semi_r8_scope_and_crouch() {
        let base = DischargeInput {
            settings: LosAutoDischargeSettings {
                grounded_crouch: true,
                scope: LosAutoDischargeScope::AutoScope,
                ..LosAutoDischargeSettings::default()
            },
            is_scoped_weapon: true,
            is_scoped: false,
            no_scope_active: false,
            attack2_suppressed: false,
            auto_scope_ready: true,
            is_full_auto: false,
            wait_for_no_attack: false,
            shots_fired: 0,
            current_tick: 200,
            next_primary_tick: 190,
            postpone_fire_ready_tick: i32::MAX,
            grounded: true,
            movement_blocked: false,
        };

        // Unscoped with AutoScope opens scope + ducks, without firing IN_ATTACK on same tick.
        let d = decide_discharge_buttons(base);
        assert_eq!(d.inject, IN_DUCK | IN_ATTACK2);
        assert!(d.triggered_auto_scope);

        // AutoScope respects no_scope and attack2 suppression without forcing zoom.
        let noscope = decide_discharge_buttons(DischargeInput {
            no_scope_active: true,
            ..base
        });
        assert_eq!(noscope.inject, IN_DUCK);
        assert!(!noscope.triggered_auto_scope);

        let suppr = decide_discharge_buttons(DischargeInput {
            attack2_suppressed: true,
            ..base
        });
        assert_eq!(suppr.inject, IN_DUCK);

        // Require scope does nothing until scoped.
        let req = decide_discharge_buttons(DischargeInput {
            settings: LosAutoDischargeSettings {
                scope: LosAutoDischargeScope::Require,
                grounded_crouch: false,
                ..LosAutoDischargeSettings::default()
            },
            ..base
        });
        assert_eq!(req, DischargeDecision::default());

        // Scoped semi-auto fires on ready tick, releases for 1 tick when shots_fired >= 1.
        let fire = decide_discharge_buttons(DischargeInput { is_scoped: true, ..base });
        assert_eq!(fire.inject, IN_DUCK | IN_ATTACK);
        let release = decide_discharge_buttons(DischargeInput {
            is_scoped: true,
            shots_fired: 1,
            ..base
        });
        assert_eq!(release.clear, IN_ATTACK);
        assert_eq!(release.inject, IN_DUCK);

        // R8 holds through cocking even when next_primary_tick > current_tick.
        let r8 = decide_discharge_buttons(DischargeInput {
            is_scoped_weapon: false,
            next_primary_tick: 220,
            postpone_fire_ready_tick: 213,
            grounded: false,
            ..base
        });
        assert_eq!(r8.inject, IN_ATTACK);

        // Full auto holds continuously regardless of shots_fired; movement_blocked suppresses IN_DUCK.
        let auto = decide_discharge_buttons(DischargeInput {
            is_scoped_weapon: false,
            is_full_auto: true,
            shots_fired: 5,
            movement_blocked: true,
            ..base
        });
        assert_eq!(auto.inject, IN_ATTACK);
        assert_eq!(auto.clear, 0);

        // Full auto does not pre-hold IN_ATTACK while deploying (shots_fired=0 and next_primary_tick > current_tick),
        // but keeps holding through spray even when next_primary_tick is ahead of current_tick.
        let deploy_wait = decide_discharge_buttons(DischargeInput {
            is_scoped_weapon: false,
            is_full_auto: true,
            next_primary_tick: 210,
            grounded: false,
            ..base
        });
        assert_eq!(deploy_wait, DischargeDecision::default());
        let spray_hold = decide_discharge_buttons(DischargeInput {
            is_scoped_weapon: false,
            is_full_auto: true,
            shots_fired: 3,
            next_primary_tick: 210,
            grounded: false,
            ..base
        });
        assert_eq!(spray_hold.inject, IN_ATTACK);

        // WaitForNoAttack must release IN_ATTACK and suppress AutoScope so CS2 unlocks primary fire.
        let wait_release = decide_discharge_buttons(DischargeInput {
            is_full_auto: true,
            wait_for_no_attack: true,
            ..base
        });
        assert_eq!(wait_release.inject, IN_DUCK);
        assert_eq!(wait_release.clear, IN_ATTACK);
        assert!(!wait_release.triggered_auto_scope);
    }

    #[test]
    fn cone_fov_uses_effective_shot_direction_when_snap_compensates_recoil() {
        let desired = (10.0, 20.0);
        let late_spray_punch = Vec3::new(-13.0, 3.0, 0.0);
        // After snap compensation pulled raw_angles down to desired - punch (pitch=23, yaw=17),
        // raw_angles is >10 deg away from desired, while effective shot angle (raw + punch) is on target.
        let snapped_raw = apply_recoil_compensation(desired, late_spray_punch, true, None);
        let snap_vm = ViewMagnetSettings {
            kind: ViewMagnetKind::Cone,
            fov_degrees: 20.0,
            camera_sync: ViewMagnetCameraSync::Snap,
            recoil_compensation: true,
            ..ViewMagnetSettings::default()
        };
        assert!(angular_distance_deg(snapped_raw, desired) > 10.0);
        assert!(cone_angular_distance_deg(snapped_raw, desired, late_spray_punch, &snap_vm, None) < 0.1);

        // Aiming >10 deg away from both camera and compensated shot vector still drops lock.
        let far_raw = (snapped_raw.0, snapped_raw.1 + 15.0);
        assert!(cone_angular_distance_deg(far_raw, desired, late_spray_punch, &snap_vm, None) > 10.0);

        // Silent mode never pulls camera angles down, so cone uses raw_angles only.
        let silent_vm = ViewMagnetSettings {
            camera_sync: ViewMagnetCameraSync::Silent,
            ..snap_vm
        };
        assert!(cone_angular_distance_deg(snapped_raw, desired, late_spray_punch, &silent_vm, None) > 10.0);
    }

    #[test]
    fn step_then_compensate_applies_full_horizontal_recoil_when_on_target() {
        let desired = (5.0, 10.0);
        let horizontal_flip_punch = Vec3::new(-12.0, -4.5, 0.0);
        // Player aim was already locked onto desired; max turn 60 deg/s (~0.9375 deg/tick)
        // clamps uncompensated base aim first, then full -punch compensation is applied.
        let (aim_p, aim_y) = step_angles_toward(desired, desired, Some(60.0), TICK_DT);
        let compensated = apply_recoil_compensation((aim_p, aim_y), horizontal_flip_punch, true, None);
        assert!((compensated.0 - 17.0).abs() < 1e-4);
        assert!((compensated.1 - 14.5).abs() < 1e-4);
    }

    #[test]
    fn ray_budget_caps_per_tick_and_resets_next_tick() {
        let mut state = State::default();
        for _ in 0..MAX_RAYS_PER_TICK {
            assert!(state.consume_ray(10));
        }
        assert!(!state.consume_ray(10));
        assert!(state.consume_ray(11));
    }

    #[test]
    fn assist_hook_lifecycle_tracks_attach_rollback_and_unconfirmed_detach() {
        let _lock = crate::NATIVE_IMPORT_TEST.lock().unwrap();
        let mut state = State::default();
        let mut calls = Vec::new();
        for enabled in [false, true, true, false] {
            state
                .hook
                .apply_with(enabled, |value| {
                    calls.push(value);
                    true
                })
                .unwrap();
        }
        assert_eq!(calls, [true, false]);
        assert!(state.is_clean());

        let attach_err = state.hook.apply_with(true, |value| !value).unwrap_err();
        assert_eq!(attach_err.scope, Scope::Mechanism(Mechanism::CommandAssist));
        assert!(state.is_clean());

        state.hook.apply_with(true, |value| value).unwrap();
        assert_eq!(state.hook.apply_with(false, |_| false).unwrap_err().scope, Scope::Global);
        assert!(!state.is_clean());
        state.hook.apply_with(false, |value| !value).unwrap();
        assert!(state.is_clean());
    }
}
