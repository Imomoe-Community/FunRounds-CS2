// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

use crate::{Mode, TeamFilter};
use rand::seq::IndexedRandom;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema), schemars(with = "KnifeInput"))]
pub struct KnifeAllocation {
    t: u8,
    ct: u8,
}

impl KnifeAllocation {
    pub const fn recipients(self) -> TeamFilter {
        match (self.t > 0, self.ct > 0) {
            (true, true) => TeamFilter::All,
            (true, false) => TeamFilter::Terrorists,
            (false, true) => TeamFilter::CounterTerrorists,
            (false, false) => TeamFilter::None,
        }
    }

    pub const fn extras_for(self, team: i32) -> u8 {
        match team {
            2 => self.t.saturating_sub(1),
            3 => self.ct.saturating_sub(1),
            _ => 0,
        }
    }

    pub const fn has_extras(self) -> bool {
        self.t > 1 || self.ct > 1
    }
}

impl From<TeamFilter> for KnifeAllocation {
    fn from(filter: TeamFilter) -> Self {
        Self {
            t: u8::from(filter.matches(2)),
            ct: u8::from(filter.matches(3)),
        }
    }
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(untagged)]
enum KnifeInput {
    Legacy(TeamFilter),
    Count(KnifeCounts),
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
struct KnifeCounts {
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[cfg_attr(feature = "schema", schemars(range(max = 8)))]
    all: Option<u8>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[cfg_attr(feature = "schema", schemars(range(max = 8)))]
    t: Option<u8>,
    #[serde(default, deserialize_with = "crate::config::present")]
    #[cfg_attr(feature = "schema", schemars(transform = crate::config::non_null))]
    #[cfg_attr(feature = "schema", schemars(range(max = 8)))]
    ct: Option<u8>,
}

impl<'de> Deserialize<'de> for KnifeAllocation {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let allocation = match KnifeInput::deserialize(deserializer)? {
            KnifeInput::Legacy(filter) => filter.into(),
            KnifeInput::Count(KnifeCounts { all: Some(_), t, ct }) if t.is_some() || ct.is_some() => {
                return Err(serde::de::Error::custom("give_knife: all cannot be combined with t or ct"));
            }
            KnifeInput::Count(KnifeCounts { all: Some(all), .. }) => Self { t: all, ct: all },
            KnifeInput::Count(KnifeCounts { t, ct, .. }) => Self {
                t: t.unwrap_or(0),
                ct: ct.unwrap_or(0),
            },
        };
        // Keep a full server from filling the entity pool with a single
        // configuration value; regular knives still use the native inventory.
        const MAX_KNIVES_PER_PLAYER: u8 = 8;
        if allocation.t.max(allocation.ct) > MAX_KNIVES_PER_PLAYER {
            return Err(serde::de::Error::custom("give_knife: counts must be between 0 and 8"));
        }
        Ok(allocation)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
/// Inventory category for supported canonical item IDs.
pub enum WeaponSlot {
    Primary = 0,
    Secondary = 1,
    Knife = 2,
    /// Extra equipment category; unlike firearm slots, it can contain multiple items.
    Extra = 3,
}

/// Canonical item ID, engine classname and stock economy index (S2SDK WeaponDefIndex).
/// An unused economy index is zero when not supplied by the paired descriptor.
const ITEM_CLASSES: &[(&str, &str, u16)] = &[
    ("ak47", "weapon_ak47", 7),
    ("m4a1", "weapon_m4a1", 16),
    ("m4a1_silencer", "weapon_m4a1_silencer", 60),
    ("galilar", "weapon_galilar", 13),
    ("famas", "weapon_famas", 10),
    ("aug", "weapon_aug", 8),
    ("sg556", "weapon_sg556", 39),
    ("mag7", "weapon_mag7", 27),
    ("awp", "weapon_awp", 9),
    ("ssg08", "weapon_ssg08", 40),
    ("g3sg1", "weapon_g3sg1", 11),
    ("scar20", "weapon_scar20", 38),
    ("mac10", "weapon_mac10", 17),
    ("mp9", "weapon_mp9", 34),
    ("mp7", "weapon_mp7", 33),
    ("mp5sd", "weapon_mp5sd", 23),
    ("ump45", "weapon_ump45", 24),
    ("p90", "weapon_p90", 19),
    ("bizon", "weapon_bizon", 26),
    ("nova", "weapon_nova", 35),
    ("xm1014", "weapon_xm1014", 25),
    ("sawedoff", "weapon_sawedoff", 29),
    ("m249", "weapon_m249", 14),
    ("negev", "weapon_negev", 28),
    ("glock", "weapon_glock", 4),
    ("hkp2000", "weapon_hkp2000", 32),
    ("usp_silencer", "weapon_usp_silencer", 61),
    ("p250", "weapon_p250", 36),
    ("fiveseven", "weapon_fiveseven", 3),
    ("tec9", "weapon_tec9", 30),
    ("cz75a", "weapon_cz75a", 63),
    ("deagle", "weapon_deagle", 1),
    ("elite", "weapon_elite", 2),
    ("revolver", "weapon_revolver", 64),
    ("knife", "weapon_knife", 42),
    ("taser", "weapon_taser", 31),
    ("healthshot", "weapon_healthshot", 0),
    ("hegrenade", "weapon_hegrenade", 44),
    ("flashbang", "weapon_flashbang", 43),
    ("smokegrenade", "weapon_smokegrenade", 45),
    ("molotov", "weapon_molotov", 46),
    ("incgrenade", "weapon_incgrenade", 48),
    ("decoy", "weapon_decoy", 47),
    ("c4", "weapon_c4", 49),
];

/// Converts a canonical item ID to the engine classname used at the adapter boundary.
pub fn item_classname(item: &str) -> Option<&'static str> {
    item_profile(item).map(|(classname, _)| classname)
}

/// Looks up the engine classname and stock economy definition for a canonical item ID.
pub(crate) fn item_profile(item: &str) -> Option<(&'static str, u16)> {
    ITEM_CLASSES
        .iter()
        .find_map(|(id, classname, definition)| (*id == item).then_some((*classname, *definition)))
}

/// Normalizes a canonical item ID, event item name, or engine classname to its canonical ID.
pub fn item_id(item: &str) -> Option<&'static str> {
    let item = item.strip_prefix("weapon_").unwrap_or(item);
    match item {
        "knife_t" | "knife_ct" | "knife_default_ct" | "knife_default_t" | "knife_projectile" => Some("knife"),
        _ => ITEM_CLASSES.iter().find_map(|(id, _, _)| (*id == item).then_some(*id)),
    }
}

/// Returns the loadout slot used by a supported canonical item ID.
pub fn weapon_slot(weapon: &str) -> Option<WeaponSlot> {
    match weapon {
        "ak47" | "m4a1" | "m4a1_silencer" | "galilar" | "famas" | "aug" | "sg556" | "mag7" | "awp" | "ssg08" | "g3sg1" | "scar20" | "mac10"
        | "mp9" | "mp7" | "mp5sd" | "ump45" | "p90" | "bizon" | "nova" | "xm1014" | "sawedoff" | "m249" | "negev" => Some(WeaponSlot::Primary),
        "glock" | "hkp2000" | "usp_silencer" | "p250" | "fiveseven" | "tec9" | "cz75a" | "deagle" | "elite" | "revolver" => {
            Some(WeaponSlot::Secondary)
        }
        "knife" => Some(WeaponSlot::Knife),
        "taser" | "healthshot" | "hegrenade" | "flashbang" | "smokegrenade" | "molotov" | "incgrenade" | "decoy" => Some(WeaponSlot::Extra),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WeaponLoadout {
    pub(crate) give: Vec<String>,
    pub(crate) pick: Vec<WeaponPick>,
    pub per_spawn: bool,
}

impl WeaponLoadout {
    pub fn is_empty(&self) -> bool {
        self.give.is_empty() && self.pick.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WeaponPick {
    pub(crate) from: Vec<String>,
    pub(crate) draw: WeaponDraw,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum WeaponDraw {
    PerSlot,
    Count { count: usize, distinct_slots: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KillLoadout {
    pub(crate) weapons: Option<Vec<String>>,
}

impl Mode {
    pub fn weapons_candidates(&self) -> impl Iterator<Item = &str> {
        self.weapons
            .give
            .iter()
            .chain(self.weapons.pick.iter().flat_map(|pick| &pick.from))
            .map(String::as_str)
    }

    pub fn contains_candidate(&self, item: &str) -> bool {
        self.weapons_candidates().any(|candidate| candidate == item)
    }

    pub fn select_equipment(&self, rng: &mut impl rand::Rng) -> Vec<&str> {
        let mut selected: Vec<_> = self.weapons.give.iter().map(String::as_str).collect();
        for pick in &self.weapons.pick {
            let mut pool = Vec::new();
            for item in pick.from.iter().map(String::as_str) {
                if !pool.contains(&item) {
                    pool.push(item);
                }
            }
            match pick.draw {
                WeaponDraw::PerSlot => {
                    for slot in [WeaponSlot::Primary, WeaponSlot::Secondary, WeaponSlot::Extra] {
                        let candidates: Vec<_> = pool.iter().copied().filter(|item| weapon_slot(item) == Some(slot)).collect();
                        selected.extend(candidates.choose(rng).copied());
                    }
                }
                WeaponDraw::Count { count, distinct_slots } => {
                    let start = selected.len();
                    for _ in 0..count {
                        let available = if distinct_slots {
                            pool.iter()
                                .copied()
                                .filter(|item| {
                                    let slot = weapon_slot(item);
                                    selected[start..].iter().all(|prior| {
                                        *prior != *item
                                            && !(matches!(slot, Some(WeaponSlot::Primary | WeaponSlot::Secondary)) && weapon_slot(prior) == slot)
                                    })
                                })
                                .collect::<Vec<_>>()
                        } else {
                            Vec::new()
                        };
                        selected.push(*available.choose(rng).or_else(|| pool.choose(rng)).expect("validated draw pool"));
                    }
                }
            }
        }
        selected
    }

    pub fn kill_loadout_candidates(&self) -> Vec<&str> {
        let Some(upgrade) = &self.kill_loadout else { return Vec::new() };
        let mut candidates = Vec::new();
        let mut add = |item| {
            if !candidates.contains(&item) {
                candidates.push(item);
            }
        };
        if let Some(pool) = &upgrade.weapons {
            pool.iter().map(String::as_str).for_each(add);
        } else {
            self.weapons_candidates().for_each(&mut add);
        }
        candidates
    }

    /// Prefer an upgrade outside the excluded entity classes, falling back to the configured pool.
    pub fn select_kill_weapon_excluding(&self, rng: &mut impl rand::Rng, excluded: &[&str]) -> Result<&str, String> {
        let candidates = self.kill_loadout_candidates();
        let preferred = candidates.iter().copied().filter(|weapon| !excluded.contains(weapon)).collect::<Vec<_>>();
        preferred
            .choose(rng)
            .or_else(|| candidates.choose(rng))
            .copied()
            .ok_or_else(|| format!("{}: kill loadout has no candidates", self.id))
    }
}

pub fn self_push_force(weapon: &str) -> Option<f32> {
    match crate::item_id(weapon)? {
        "nova" | "mag7" | "sawedoff" | "xm1014" | "ssg08" => Some(700.0),
        "awp" | "scar20" | "g3sg1" => Some(1300.0),
        "deagle" | "revolver" => Some(450.0),
        "taser" => Some(135.0),
        weapon if matches!(weapon_slot(weapon), Some(WeaponSlot::Primary | WeaponSlot::Secondary)) => Some(135.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::weapon_slot;
    use crate::Config;
    use rand::{SeedableRng, rngs::StdRng};
    use std::collections::HashSet;

    #[test]
    fn seeded_selection_uses_each_configured_slot() {
        const SOURCE: &str = r#"{
    "modes": [
        {
            "id": "slot-selection",
            "enabled": true,
            "name": "Slot selection",
            "description": "Synthetic per-slot candidates",
            "loadout": {
                "weapons": [
                    "ak47",
                    "m4a1",
                    "glock",
                    "usp_silencer",
                    "hegrenade"
                ]
            }
        }
    ]
}"#;
        let config = Config::parse(SOURCE).unwrap();
        let mut pairs = HashSet::new();
        for seed in 0..128 {
            let mut rng = StdRng::seed_from_u64(seed);
            let guns = config.modes[0].select_equipment(&mut rng);
            assert_eq!(guns.len(), 3, "seed={seed}; config={SOURCE}");
            assert!(["ak47", "m4a1"].contains(&guns[0]), "seed={seed}; config={SOURCE}");
            assert!(["glock", "usp_silencer"].contains(&guns[1]), "seed={seed}; config={SOURCE}");
            assert_eq!(guns[2], "hegrenade", "seed={seed}; config={SOURCE}");
            pairs.insert(guns);
        }
        assert_eq!(pairs.len(), 4, "seed range 0..128; config={SOURCE}");
    }

    #[test]
    fn recognizes_all_ordinary_guns_and_extra_equipment() {
        let primaries = [
            "ak47",
            "m4a1",
            "m4a1_silencer",
            "galilar",
            "famas",
            "aug",
            "sg556",
            "mag7",
            "awp",
            "ssg08",
            "g3sg1",
            "scar20",
            "mac10",
            "mp9",
            "mp7",
            "mp5sd",
            "ump45",
            "p90",
            "bizon",
            "nova",
            "xm1014",
            "sawedoff",
            "m249",
            "negev",
        ];
        let secondaries = [
            "glock",
            "hkp2000",
            "usp_silencer",
            "p250",
            "fiveseven",
            "tec9",
            "cz75a",
            "deagle",
            "elite",
            "revolver",
        ];
        let extras = [
            "taser",
            "healthshot",
            "hegrenade",
            "flashbang",
            "smokegrenade",
            "molotov",
            "incgrenade",
            "decoy",
        ];
        assert!(
            primaries
                .iter()
                .all(|weapon| matches!(weapon_slot(weapon), Some(super::WeaponSlot::Primary)))
        );
        assert!(
            secondaries
                .iter()
                .all(|weapon| matches!(weapon_slot(weapon), Some(super::WeaponSlot::Secondary)))
        );
        assert!(matches!(weapon_slot("knife"), Some(super::WeaponSlot::Knife)));
        assert!(extras.iter().all(|weapon| matches!(weapon_slot(weapon), Some(super::WeaponSlot::Extra))));
        assert_eq!(primaries.len(), 24);
        assert_eq!(secondaries.len(), 10);
        assert!(weapon_slot("c4").is_none());
    }

    #[test]
    fn healthshot_uses_existing_equipment_draws_without_custom_healing() {
        let source = r#"{
    "modes": [
        {
            "id": "normal",
            "enabled": true,
            "name": "Normal",
            "description": "Healthshot as extra equipment",
            "loadout": {
                "weapons": [
                    "ak47",
                    "healthshot",
                    "hegrenade"
                ]
            }
        },
        {
            "id": "random",
            "enabled": true,
            "name": "Random",
            "description": "Healthshot in a random loadout",
            "loadout": {
                "weapons": {"pick":[{"from":["healthshot"],"count":2}], "per_spawn":true}
            }
        },
        {
            "id": "kill",
            "enabled": true,
            "name": "Kill",
            "description": "Healthshot in a kill loadout",
            "loadout": {
                "weapons": ["glock"],
                "kill_loadout": {"weapons":["glock","healthshot"]}
            }
        },
        {
            "id": "random-start-kill",
            "enabled": true,
            "name": "Random-start kill",
            "description": "Healthshot in a random-start kill loadout",
            "loadout": {
                "weapons": [
                    "ak47",
                    "healthshot"
                ],
                "kill_loadout": {}
            }
        }
    ]
}"#;
        let config = Config::parse(source).unwrap();
        assert!(config.healthshot.is_none());
        assert!(
            Config::parse(&source.replacen('{', r#"{"healthshot":{},"#, 1))
                .unwrap()
                .healthshot
                .is_some()
        );
        assert_eq!(super::item_classname("healthshot"), Some("weapon_healthshot"));
        assert_eq!(super::item_id("weapon_healthshot"), Some("healthshot"));
        let mut observed = HashSet::new();
        for seed in 0..32 {
            let mut rng = StdRng::seed_from_u64(seed);
            let equipment = config.modes[0].select_equipment(&mut rng);
            assert_eq!(equipment.len(), 2);
            assert_eq!(equipment[0], "ak47");
            observed.insert(equipment[1]);
        }
        assert_eq!(observed, HashSet::from(["healthshot", "hegrenade"]));
        let mut rng = StdRng::seed_from_u64(0);
        assert_eq!(config.modes[1].select_equipment(&mut rng), ["healthshot", "healthshot"]);
        assert_eq!(config.modes[2].select_equipment(&mut rng), ["glock"]);
        assert_eq!(config.modes[2].select_kill_weapon_excluding(&mut rng, &["glock"]), Ok("healthshot"));
        assert_eq!(config.modes[3].select_equipment(&mut rng), ["ak47", "healthshot"]);
        assert_eq!(config.modes[3].select_kill_weapon_excluding(&mut rng, &["ak47"]), Ok("healthshot"));
    }

    #[test]
    fn extra_equipment_is_one_shared_selection_after_existing_slots() {
        let config = crate::Config::parse(
            r#"{
    "modes": [
        {
            "id": "mixed-equipment",
            "enabled": true,
            "name": "Mixed equipment",
            "description": "Synthetic primary, secondary, and extra slots",
            "loadout": {
                "weapons": [
                    "ak47",
                    "glock",
                    "hegrenade",
                    "flashbang"
                ],
                "replenish": [
                    "hegrenade",
                    "flashbang"
                ]
            }
        }
    ]
}"#,
        )
        .unwrap();
        let mut rng = StdRng::seed_from_u64(44);
        let mode = &config.modes[0];
        let guns = mode.select_equipment(&mut rng);
        assert_eq!(guns.len(), 3);
        assert!(matches!(weapon_slot(guns[0]), Some(super::WeaponSlot::Primary)));
        assert!(matches!(weapon_slot(guns[1]), Some(super::WeaponSlot::Secondary)));
        assert!(matches!(weapon_slot(guns[2]), Some(super::WeaponSlot::Extra)));
        assert!(mode.replenish.iter().any(|kind| kind.item_id() == guns[2]));
    }
}
