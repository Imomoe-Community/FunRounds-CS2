// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::primitives::OptionalOverride;
use crate::{Ammo, GrenadeKind};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum WeaponsPolicy {
    #[default]
    Merge,
    Replace,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum WeaponDrawScope {
    #[default]
    Shared,
    PerPlayer,
    PerSpawn,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum WeaponPoolInput {
    List(Vec<String>),
    Group(#[cfg_attr(feature = "schema", schemars(regex(pattern = "^@.+$")))] String),
}

impl WeaponPoolInput {
    pub fn resolve(self, groups: &BTreeMap<String, Vec<String>>, path: &str, owner: &str) -> Result<Vec<String>, String> {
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
                if !crate::shared_config::supported_equipment_id(&entry) {
                    return Err(crate::shared_config::equipment_input_error(owner, &entry));
                }
                items.push(entry);
            }
        }
        if items.is_empty() {
            return Err(format!("{path}: equipment pool must not be empty"));
        }
        Ok(items)
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct WeaponPickInput {
    pub from: Option<WeaponPoolInput>,
    #[serde(default)]
    pub per_slot: bool,
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 16)))]
    pub count: Option<usize>,
    #[serde(default)]
    pub distinct_slots: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct WeaponsPlanFieldsInput {
    pub give: Vec<String>,
    pub pick: Vec<WeaponPickInput>,
    #[serde(default)]
    pub draw: WeaponDrawScope,
    pub draw_group: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum WeaponsPlanInput {
    Shorthand(WeaponPoolInput),
    Explicit(WeaponsPlanFieldsInput),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WeaponPickSpec {
    pub from: Vec<String>,
    pub draw: crate::equipment::WeaponDraw,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WeaponsPlan {
    pub give: Vec<String>,
    pub pick: Vec<WeaponPickSpec>,
    pub draw: WeaponDrawScope,
    pub draw_group: String,
}

impl Default for WeaponsPlan {
    fn default() -> Self {
        Self {
            give: Vec::new(),
            pick: Vec::new(),
            draw: WeaponDrawScope::Shared,
            draw_group: "default".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CanonicalWeaponsPlan {
    pub give: Vec<String>,
    pub pick: Vec<WeaponPickSpec>,
}

impl WeaponsPlan {
    pub fn is_empty(&self) -> bool {
        self.give.is_empty() && self.pick.is_empty()
    }

    pub fn shared_cache_key(&self) -> Option<(String, CanonicalWeaponsPlan)> {
        (self.draw == WeaponDrawScope::Shared && !self.is_empty()).then(|| {
            (
                self.draw_group.clone(),
                CanonicalWeaponsPlan {
                    give: self.give.clone(),
                    pick: self.pick.clone(),
                },
            )
        })
    }

    pub fn candidates(&self) -> impl Iterator<Item = &str> {
        self.give
            .iter()
            .map(String::as_str)
            .chain(self.pick.iter().flat_map(|p| p.from.iter().map(String::as_str)))
    }

    pub fn contains_candidate(&self, id: &str) -> bool {
        self.candidates().any(|item| item == id)
    }

    pub fn sample(&self, rng: &mut impl rand::Rng) -> Vec<String> {
        crate::equipment::sample_weapon_loadout(&self.give, self.pick.iter().map(|p| (p.from.as_slice(), p.draw)), rng)
            .into_iter()
            .map(str::to_owned)
            .collect()
    }
}

impl WeaponsPlanInput {
    pub fn resolve(self, policy: WeaponsPolicy, groups: &BTreeMap<String, Vec<String>>, owner: &str) -> Result<WeaponsPlan, String> {
        use crate::equipment::WeaponDraw;
        let fields = match self {
            Self::Shorthand(WeaponPoolInput::List(items)) if items.is_empty() => {
                if policy != WeaponsPolicy::Replace {
                    return Err(format!(
                        "{owner}.loadout.weapons: empty array `[]` requires `\"weapons_policy\": \"replace\"` to clear inherited weapons"
                    ));
                }
                return Ok(WeaponsPlan::default());
            }
            Self::Shorthand(from) => WeaponsPlanFieldsInput {
                pick: vec![WeaponPickInput {
                    from: Some(from),
                    per_slot: true,
                    count: None,
                    distinct_slots: false,
                }],
                draw: WeaponDrawScope::Shared,
                draw_group: None,
                ..WeaponsPlanFieldsInput::default()
            },
            Self::Explicit(fields) => fields,
        };
        for item in &fields.give {
            if !crate::shared_config::supported_equipment_id(item) {
                return Err(crate::shared_config::equipment_input_error(owner, item));
            }
        }
        let mut pick = Vec::new();
        for item in fields.pick {
            let from = item
                .from
                .ok_or_else(|| format!("{owner}.loadout.weapons.pick: `from` is required"))?
                .resolve(groups, &format!("{owner}.loadout.weapons.pick.from"), owner)?;
            let draw = if item.per_slot {
                if item.count.is_some() || item.distinct_slots {
                    return Err(format!(
                        "{owner}.loadout.weapons: per_slot cannot be combined with count or distinct_slots"
                    ));
                }
                WeaponDraw::PerSlot
            } else {
                let count = item.count.unwrap_or(1);
                if !(1..=16).contains(&count) || (item.distinct_slots && count == 1) {
                    return Err(format!("{owner}.loadout.weapons: count must be 1..=16; distinct_slots needs count > 1"));
                }
                WeaponDraw::Count {
                    count,
                    distinct_slots: item.distinct_slots,
                }
            };
            pick.push(WeaponPickSpec { from, draw });
        }
        let draw_group = match fields.draw_group {
            Some(group) if group.trim().is_empty() => {
                return Err(format!("{owner}.loadout.weapons.draw_group must be non-empty"));
            }
            Some(group) => group,
            None => "default".into(),
        };
        Ok(WeaponsPlan {
            give: fields.give,
            pick,
            draw: fields.draw,
            draw_group,
        })
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct LoadoutPackInput {
    #[serde(default)]
    pub weapons_policy: Option<WeaponsPolicy>,
    pub clear: Option<bool>,
    pub weapons: OptionalOverride<WeaponsPlanInput>,
    #[cfg_attr(feature = "schema", schemars(range(min = 0, max = 8)))]
    pub knives: Option<u8>,
    pub ammo: Option<Ammo>,
    pub fast_switch: Option<bool>,
    pub replenish: Option<Vec<GrenadeKind>>,
    pub allow_full_magazine_reload: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadoutPack {
    pub clear: bool,
    pub weapons: WeaponsPlan,
    pub knives: u8,
    pub ammo: Ammo,
    pub fast_switch: bool,
    pub replenish: Vec<GrenadeKind>,
    pub allow_full_magazine_reload: bool,
}

impl Default for LoadoutPack {
    fn default() -> Self {
        Self {
            clear: false,
            weapons: WeaponsPlan::default(),
            knives: 0,
            ammo: Ammo::Inherit,
            fast_switch: false,
            replenish: Vec::new(),
            allow_full_magazine_reload: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadoutLayer {
    pub weapons_policy: WeaponsPolicy,
    pub clear: Option<bool>,
    pub weapons: Option<Option<WeaponsPlan>>,
    pub knives: Option<u8>,
    pub ammo: Option<Ammo>,
    pub fast_switch: Option<bool>,
    pub replenish: Option<Vec<GrenadeKind>>,
    pub allow_full_magazine_reload: Option<bool>,
}

impl LoadoutPackInput {
    pub fn resolve(self, groups: &BTreeMap<String, Vec<String>>, owner: &str) -> Result<LoadoutLayer, String> {
        let policy = self.weapons_policy.unwrap_or_default();
        if let Some(knives) = self.knives
            && knives > 8
        {
            return Err(format!("{owner}.loadout.knives must be in 0..=8"));
        }
        let weapons = match self.weapons {
            OptionalOverride::Unset => None,
            OptionalOverride::Clear => Some(None),
            OptionalOverride::Value(plan) => Some(Some(plan.resolve(policy, groups, owner)?)),
        };
        if let Some(ref items) = self.replenish
            && let Some((index, item)) = items.iter().enumerate().find(|(index, item)| items[..*index].contains(item))
        {
            return Err(format!("{owner}.loadout.replenish.{index}: duplicate grenade {}", item.item_id()));
        }
        Ok(LoadoutLayer {
            weapons_policy: policy,
            clear: self.clear,
            weapons,
            knives: self.knives,
            ammo: self.ammo,
            fast_switch: self.fast_switch,
            replenish: self.replenish,
            allow_full_magazine_reload: self.allow_full_magazine_reload,
        })
    }
}

impl LoadoutLayer {
    /// Merge an overlay `LoadoutLayer` into a lower `LoadoutLayer` during DAG/pack composition.
    pub fn compose(&mut self, overlay: Self) {
        if let Some(v) = overlay.clear {
            self.clear = Some(v);
        }
        match overlay.weapons {
            None => {
                if overlay.weapons_policy == WeaponsPolicy::Replace {
                    self.weapons = Some(None);
                    self.weapons_policy = WeaponsPolicy::Replace;
                }
            }
            Some(None) => {
                self.weapons = Some(None);
                self.weapons_policy = WeaponsPolicy::Replace;
            }
            Some(Some(plan)) => {
                if overlay.weapons_policy == WeaponsPolicy::Replace {
                    self.weapons = Some(Some(plan));
                    self.weapons_policy = WeaponsPolicy::Replace;
                } else {
                    match &mut self.weapons {
                        Some(Some(existing)) => merge_weapon_plans(existing, plan),
                        _ => self.weapons = Some(Some(plan)),
                    }
                }
            }
        }
        if let Some(v) = overlay.knives {
            self.knives = Some(v);
        }
        if let Some(v) = overlay.ammo {
            self.ammo = Some(v);
        }
        if let Some(v) = overlay.fast_switch {
            self.fast_switch = Some(v);
        }
        if let Some(v) = overlay.replenish {
            self.replenish = Some(v);
        }
        if let Some(v) = overlay.allow_full_magazine_reload {
            self.allow_full_magazine_reload = Some(v);
        }
    }

    pub fn materialize(&self) -> LoadoutPack {
        LoadoutPack {
            clear: self.clear.unwrap_or(false),
            weapons: self.weapons.as_ref().and_then(|w| w.clone()).unwrap_or_default(),
            knives: self.knives.unwrap_or(0),
            ammo: self.ammo.unwrap_or(Ammo::Inherit),
            fast_switch: self.fast_switch.unwrap_or(false),
            replenish: self.replenish.clone().unwrap_or_default(),
            allow_full_magazine_reload: self.allow_full_magazine_reload.unwrap_or(false),
        }
    }
}

fn merge_weapon_plans(base: &mut WeaponsPlan, overlay: WeaponsPlan) {
    base.give.extend(overlay.give);
    base.pick.extend(overlay.pick);
    if overlay.draw != WeaponDrawScope::Shared || base.draw == WeaponDrawScope::Shared {
        base.draw = overlay.draw;
    }
    if overlay.draw_group != "default" {
        base.draw_group = overlay.draw_group;
    }
}
