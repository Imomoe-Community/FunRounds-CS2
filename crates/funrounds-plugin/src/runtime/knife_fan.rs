// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::{Fault, LivePlayer, s2sdk, shooting};
use crate::{
    capability::Probe,
    projectiles::{FanLaunch, forward},
};
use funrounds_core::v2::KnifeFanSettings;
use plugify::Vec3;

// SourceSDK MASK_SHOT: world geometry, windows, hitboxes and player bodies.
const SHOT_MASK: i32 = 0x1c_1003;

pub(super) fn probe(knives: Probe) -> Probe {
    let mut probe = crate::effects::weapon_rules::knife_fan_input_probe();
    probe.include(knives);
    crate::capability::imports!(probe; __s2sdk_TraceLine, __s2sdk_GetMaxClients, __s2sdk_GetClientAbsOrigin);
    probe
}

fn trace(player: LivePlayer, from: Vec3, to: Vec3) -> Option<(f32, bool, i32, bool)> {
    let (mut end, mut fraction, mut hit, mut entity, mut solid) = (Vec3::default(), f64::NAN, false, -1, false);
    s2sdk::TraceLine(
        &from,
        &to,
        SHOT_MASK,
        player.pawn_handle,
        &mut end,
        &mut fraction,
        &mut hit,
        &mut entity,
        &mut solid,
    );
    (0.0..=1.0).contains(&fraction).then_some((fraction as f32, hit, entity, solid))
}

fn ring_angles(yaw: f32, count: u8) -> impl Iterator<Item = Vec3> {
    (0..count).map(move |index| Vec3 {
        x: 0.0,
        y: yaw + 360.0 * f32::from(index) / f32::from(count),
        z: 0.0,
    })
}

fn offset(from: Vec3, to: Vec3) -> Vec3 {
    Vec3 {
        x: to.x - from.x,
        y: to.y - from.y,
        z: to.z - from.z,
    }
}

fn angles(direction: Vec3) -> Vec3 {
    Vec3 {
        x: (-direction.z).atan2(direction.x.hypot(direction.y)).to_degrees(),
        y: direction.y.atan2(direction.x).to_degrees(),
        z: 0.0,
    }
}

fn waist_position(feet: Vec3, eyes: Vec3) -> Vec3 {
    let height = (eyes.z - feet.z).max(0.0);
    if height > 0.0 {
        Vec3 {
            x: eyes.x,
            y: eyes.y,
            z: feet.z + height * 0.55,
        }
    } else {
        eyes
    }
}

fn target(player: LivePlayer, muzzle: Vec3, friendly: bool, range: f32) -> Option<(i32, Vec3)> {
    let team = s2sdk::GetClientTeam(player.slot) as i32;
    let mut candidates = (0..s2sdk::GetMaxClients())
        .filter(|&slot| slot != player.slot)
        .filter_map(LivePlayer::resolve)
        .filter(|victim| {
            let other_team = s2sdk::GetClientTeam(victim.slot) as i32;
            matches!(other_team, 2 | 3) && (!friendly || other_team != team)
        })
        .filter_map(|victim| {
            let at = waist_position(s2sdk::GetClientAbsOrigin(victim.slot), s2sdk::GetClientEyePosition(victim.slot));
            let delta = offset(muzzle, at);
            let squared = delta.x * delta.x + delta.y * delta.y + delta.z * delta.z;
            (0.0 < squared && squared <= range * range).then_some((squared, victim.slot, victim.pawn_handle, at))
        })
        .collect::<Vec<_>>();
    candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    candidates.into_iter().find_map(|(_, _, pawn, at)| {
        let (fraction, hit, entity, solid) = trace(player, muzzle, at)?;
        (!solid && (if hit { entity == pawn } else { fraction == 1.0 })).then_some((pawn, angles(offset(muzzle, at))))
    })
}

fn shot(player: LivePlayer, weapon: i32, muzzle: Vec3, target: Option<i32>, angles: Vec3) -> Option<FanLaunch> {
    let direction = forward(angles);
    let point = |r: f32| Vec3 {
        x: muzzle.x + direction.x * r,
        y: muzzle.y + direction.y * r,
        z: muzzle.z + direction.z * r,
    };
    // Separate coincident ring/aimed directions; trace each muzzle so it cannot
    // jump through a nearby wall (or through a player standing at arm's length).
    let radius = if target.is_some() { 50.0 } else { 36.0 };
    let (fraction, hit, _, solid) = trace(player, muzzle, point(radius))?;
    if solid {
        return None;
    }
    let radius = if hit { (radius * fraction - 5.0).max(0.0) } else { radius };
    Some(FanLaunch {
        weapon,
        target,
        angles,
        origin: point(radius),
    })
}

pub(super) fn launches(player: LivePlayer, weapon: i32, settings: KnifeFanSettings, diagnostics: bool) -> Result<Vec<FanLaunch>, Fault> {
    let muzzle = waist_position(s2sdk::GetClientAbsOrigin(player.slot), s2sdk::GetClientEyePosition(player.slot));
    let yaw = s2sdk::GetClientEyeAngles(player.slot).y;
    let failure = |error| {
        Fault::operation_for_slot(
            "knife_fan.launch",
            player.slot,
            format!("pawn={} knife={weapon}: {error}", player.pawn_handle),
        )
    };
    let enemy = settings.auto_aim_range.and_then(|range| match shooting::teammates_are_friendly() {
        Ok(friendly) => target(player, muzzle, friendly, range),
        Err(error) => {
            if diagnostics {
                crate::logging::emit!(Warn, "combat", "{}", failure(error).to_string());
            }
            None
        }
    });
    let mut all = Vec::with_capacity(usize::from(settings.knives) + usize::from(enemy.is_some()));
    for (target, aim) in ring_angles(yaw, settings.knives)
        .map(|aim| (None, aim))
        .chain(enemy.map(|(target, aim)| (Some(target), aim)))
    {
        if let Some(launch) = shot(player, weapon, muzzle, target, aim) {
            all.push(launch);
        }
    }
    if all.is_empty() {
        return Err(failure("all fan muzzles were blocked or unavailable"));
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_uses_the_configured_total_and_spacing() {
        for n in [4, 8, 16] {
            let actual = ring_angles(-40.0, n).collect::<Vec<_>>();
            assert_eq!(actual.len(), usize::from(n));
            for (i, dir) in actual.iter().enumerate() {
                assert_eq!(dir.x, 0.0);
                assert!((dir.y - (-40.0 + i as f32 * 360.0 / f32::from(n))).abs() < 0.001);
            }
        }
    }

    #[test]
    fn waist_position_scales_between_feet_and_eyes() {
        let feet = Vec3 { x: 10.0, y: 20.0, z: 100.0 };
        let standing_eyes = Vec3 { x: 12.0, y: 22.0, z: 164.0 };
        let standing = waist_position(feet, standing_eyes);
        assert_eq!(standing.x, standing_eyes.x);
        assert_eq!(standing.y, standing_eyes.y);
        assert!((standing.z - 135.2).abs() < 0.01);

        let crouched_eyes = Vec3 { x: 12.0, y: 22.0, z: 146.0 };
        let crouched = waist_position(feet, crouched_eyes);
        assert!((crouched.z - 125.3).abs() < 0.01);

        assert_eq!(waist_position(standing_eyes, feet).z, feet.z);
    }
}
