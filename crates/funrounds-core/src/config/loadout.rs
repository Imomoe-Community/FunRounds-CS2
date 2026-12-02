// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::input::*;

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub(super) enum WeaponPool {
    List(Vec<String>),
    Group(#[cfg_attr(feature = "schema", schemars(regex(pattern = "^@.+$")))] String),
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub(super) enum WeaponLoadoutInput {
    Shorthand(WeaponPool),
    Explicit(WeaponLoadoutFields),
}

#[derive(Clone, Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct WeaponLoadoutFields {
    /// Exact canonical equipment IDs granted together.
    give: Vec<String>,
    /// Independent draws applied after give.
    pick: Vec<WeaponPickInput>,
    /// Roll on each spawn rather than sharing a round draw.
    per_spawn: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct WeaponPickInput {
    from: WeaponPool,
    #[serde(default)]
    per_slot: bool,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null, range(min = 1, max = 16)))]
    count: Option<usize>,
    #[serde(default)]
    distinct_slots: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(super) struct KillLoadoutInput {
    /// Dedicated upgrade pool; omit to use the spawn loadout candidates.
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    weapons: Option<WeaponPool>,
}

impl WeaponPool {
    fn resolve(self, groups: &BTreeMap<String, Vec<String>>, path: &str, owner: &str) -> Result<Vec<String>, String> {
        let entries = match self {
            Self::List(entries) => entries,
            Self::Group(reference) if reference.starts_with('@') => vec![reference],
            Self::Group(_) => return Err(format!("{path} must be an array or an '@group' reference")),
        };
        let mut items = Vec::new();
        for entry in entries {
            if let Some(name) = entry.strip_prefix('@') {
                let group = groups
                    .get(name)
                    .ok_or_else(|| format!("{path} references unknown weapon group '{name}'"))?;
                items.extend(group.iter().cloned());
            } else {
                validate_item(&entry, owner)?;
                items.push(entry);
            }
        }
        if items.is_empty() {
            return Err(format!("{path}: equipment pool must not be empty"));
        }
        Ok(items)
    }
}

fn validate_item(item: &str, owner: &str) -> Result<(), String> {
    if !super::resolve::supported_equipment_id(item) {
        return Err(super::resolve::equipment_input_error(owner, item));
    }
    Ok(())
}

impl WeaponLoadoutInput {
    pub(super) fn resolve(self, groups: &BTreeMap<String, Vec<String>>, owner: &str) -> Result<WeaponLoadout, String> {
        use crate::equipment::{WeaponDraw, WeaponPick};
        let fields = match self {
            Self::Shorthand(WeaponPool::List(items)) if items.is_empty() => return Ok(WeaponLoadout::default()),
            Self::Shorthand(from) => WeaponLoadoutFields {
                pick: vec![WeaponPickInput {
                    from,
                    per_slot: true,
                    count: None,
                    distinct_slots: false,
                }],
                ..WeaponLoadoutFields::default()
            },
            Self::Explicit(fields) => fields,
        };
        for item in &fields.give {
            validate_item(item, owner)?;
        }
        let mut pick = Vec::new();
        for WeaponPickInput {
            from,
            per_slot,
            count,
            distinct_slots,
        } in fields.pick
        {
            let draw = if per_slot {
                if count.is_some() || distinct_slots {
                    return Err(format!("{owner}.weapons: per_slot cannot be combined with count or distinct_slots"));
                }
                WeaponDraw::PerSlot
            } else {
                let count = count.unwrap_or(1);
                if !(1..=16).contains(&count) || (distinct_slots && count == 1) {
                    return Err(format!("{owner}.weapons: count must be 1–16; distinct_slots needs count > 1"));
                }
                WeaponDraw::Count { count, distinct_slots }
            };
            pick.push(WeaponPick {
                from: from.resolve(groups, &format!("{owner}.weapons"), owner)?,
                draw,
            });
        }
        Ok(WeaponLoadout {
            give: fields.give,
            pick,
            per_spawn: fields.per_spawn,
        })
    }
}

impl KillLoadoutInput {
    pub(super) fn resolve(self, groups: &BTreeMap<String, Vec<String>>, owner: &str) -> Result<KillLoadout, String> {
        Ok(KillLoadout {
            weapons: self
                .weapons
                .map(|pool| pool.resolve(groups, &format!("{owner}.kill_loadout.weapons"), owner))
                .transpose()?,
        })
    }
}

#[derive(Debug, Default, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub(super) struct LoadoutInput {
    /// Per-slot shorthand or explicit equipment plan; replaces the whole inherited plan.
    pub(super) weapons: Leaf<WeaponLoadoutInput>,
    /// Teams whose existing equipment is cleared on spawn.
    pub(super) clear_weapons: Leaf<TeamFilter>,
    /// Teams granted equipment from `weapons`.
    pub(super) give_weapons: Leaf<TeamFilter>,
    /// Melee knife allocation: team filter or per-team counts (`{ all }`, `{ t, ct }`); whole value replaces.
    pub(super) give_knife: Leaf<KnifeAllocation>,
    /// Ammo rule (`inherit`, `reserve`, `clip`, or `single_shot`).
    pub(super) ammo: Leaf<Ammo>,
    /// Remove weapon switch deploy delay.
    pub(super) fast_switch: Leaf<bool>,
    /// Canonical grenade IDs replenished after throwing (each must be in effective `weapons`).
    pub(super) replenish: Leaf<Vec<GrenadeKind>>,
    /// Upgrade on kill; false or null clears the inherited upgrade.
    pub(super) kill_loadout: Leaf<OptionalOverride<KillLoadoutInput>>,
    /// Forward an accepted manual reload to other alive players once.
    pub(super) reload_sync: Leaf<bool>,
    /// Allow manual reload when the magazine is already full.
    pub(super) allow_full_magazine_reload: Leaf<bool>,
    /// Control weapon dropping on death (`null` leaves host value unchanged).
    pub(super) drop_weapons: Leaf<Option<bool>>,
    /// Control grenade dropping on death (`null` leaves host value unchanged).
    pub(super) drop_grenades: Leaf<Option<bool>>,
}
