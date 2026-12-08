// Generated from imomoe_native_base.pplugin
// SPDX-License-Identifier: AGPL-3.0-or-later

#[allow(unused_imports)]
use super::aliases::*;
#[allow(unused_imports)]
use super::enums::*;
#[allow(unused_imports)]
use plugify::{Arr, Mat4x4, Str, Var, Vec2, Vec3, Vec4};

/// Game-thread click from the current recipient of a captured HUD. The button ID is a client claim; validate it against the active view before running an action.
#[allow(unused)]
pub type HudClickCallback = unsafe extern "C" fn(u64, i32, &Str);

/// Game-thread close notification after the HUD ID is retired. Reasons: 0 Explicit, 1 Replaced, 2 Death, 3 TeamChange, 4 PawnChange, 5 Disconnect, 6 MapEnd, 7 OwnerUnload, 8 ProviderUnload, 9 EntityRemoved.
#[allow(unused)]
pub type HudClosedCallback = unsafe extern "C" fn(u64, i32, i32);

/// Game-thread activation of the captured menu's footer toggle.
#[allow(unused)]
pub type CustomHudMenuToggleCallback = unsafe extern "C" fn(i32, u32);

#[allow(unused)]
pub type NativeWeaponCommandCallback = unsafe extern "C" fn(i32, i32);

/// Returns true to clear active primary and secondary attack inputs for this pawn.
#[allow(unused)]
pub type TargetAttackCallback = unsafe extern "C" fn(i32) -> bool;

/// Returns the IN_ATTACK and/or IN_ATTACK2 bits to suppress; other return bits are ignored. rawButtons is the original live active mask, plus attack bits active in the serialized command, marked as taps in either button-state encoding, or pressed in a subtick step. Release-only edges do not add attack bits.
#[allow(unused)]
pub type AttackInputFilterCallback = unsafe extern "C" fn(i32, u64) -> u64;

#[allow(unused)]
pub type ChronoAttackCallback = unsafe extern "C" fn(i32, bool) -> bool;

#[allow(unused)]
pub type RecoilImpulseFactor = unsafe extern "C" fn(i32, i32, i32) -> f32;

/// Synchronous pickup decision for exact player pawn and controller handles.
#[allow(unused)]
pub type PlayerCanAcquireCallback = unsafe extern "C" fn(i32, i32) -> i32;

/// Synchronous player damage decision with native damage type, exact weapon handle, and per-call rule scope.
#[allow(unused)]
pub type DamagePreCallback = unsafe extern "C" fn(i32, i32, i32, i32, i32, bool, f32, u32, &mut f32, &mut bool, i32, bool) -> i32;

/// Synchronous raw non-player entity damage decision with exact victim/source handles, damage type, and per-call rule scope; return zero to allow or nonzero to suppress.
#[allow(unused)]
pub type EntityDamagePreCallback = unsafe extern "C" fn(i32, i32, i32, i32, f32, u32, bool) -> i32;

/// Synchronous veto decision for a subscribed Touch implementation; any nonzero callback result suppresses the original call.
#[allow(unused)]
pub type EntityTouchPreCallback = unsafe extern "C" fn(i32, i32) -> i32;

/// Produces forward and left input for the exact airborne pawn, or returns false to keep native input.
#[allow(unused)]
pub type AirMoveAssist = unsafe extern "C" fn(i32, i32, i32, f32, f32, f32, &mut f32, &mut f32) -> bool;

/// Edits movement axes and vertical velocity for one step of the exact current pawn. Button states and Use stay native.
#[allow(unused)]
pub type PoseMoveAssist = unsafe extern "C" fn(i32, i32, i32, u64, bool, &mut f32, &mut f32, &mut f32) -> bool;

/// Determines whether the exact current pawn is entitled to a per-player movement rule.
#[allow(unused)]
pub type PlayerMovementEligibility = unsafe extern "C" fn(i32, i32, i32) -> bool;

/// Synchronous target observation for an exact live player pawn; target is -1 if no committed match and inUse reports the current E state.
#[allow(unused)]
pub type UseTargetCallback = unsafe extern "C" fn(i32, i32, bool);

/// Returns nonzero only to veto custom healthshot use for the exact player life and healthshot inventory entity.
#[allow(unused)]
pub type HealthshotCanUseCallback = unsafe extern "C" fn(i32, i32) -> i32;

/// Reports the completed native healthshot effect for exact pawn and inventory-weapon handles.
#[allow(unused)]
pub type HealthshotEffectCallback = unsafe extern "C" fn(i32, i32);

/// Synchronous pre-command assist decision for one live player pawn after suppression masks are computed.
#[allow(unused)]
pub type CommandAssistCallback = unsafe extern "C" fn(i32, u64, u64, &mut f32, &mut f32, &mut u64, &mut u64) -> u32;
