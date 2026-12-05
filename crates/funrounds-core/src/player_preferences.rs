// Copyright (C) 2026 Mai Ooizumi
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Private player store shared by the runtime and the offline converter.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const RELATIVE_PATH: &str = "funrounds/players.jsonc";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Knock {
    Off,
    #[default]
    Airborne,
    Always,
}

impl Knock {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Airborne,
            Self::Airborne => Self::Always,
            Self::Always => Self::Off,
        }
    }

    pub fn permits(self, on_ground: bool) -> bool {
        self == Self::Always || (self == Self::Airborne && !on_ground)
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "knock.off",
            Self::Airborne => "knock.airborne",
            Self::Always => "knock.always",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPreferences {
    pub knock: BTreeMap<String, Knock>,
}

impl SavedPreferences {
    pub fn validate_accounts(&self) -> Result<(), &'static str> {
        if self
            .knock
            .keys()
            .any(|key| key.parse::<u64>().ok().is_none_or(|id| id == 0 || id.to_string() != *key))
        {
            return Err("preferences file contains an invalid account key; administrator repair required");
        }
        Ok(())
    }
}
