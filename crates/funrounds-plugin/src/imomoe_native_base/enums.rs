// Generated from imomoe_native_base.pplugin
// SPDX-License-Identifier: AGPL-3.0-or-later

#[allow(unused_imports)]
use plugify::vector_enum_traits;

/// Ownership type for RAII wrappers
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
    Borrowed,
    Owned,
}
