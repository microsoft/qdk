// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`CenterSide`]: which site of a pair holds the orthogonality center
//! after a gate split or a move of the center.

/// The site that holds the orthogonality center after a call. The other
/// site of the pair is an isometry towards it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CenterSide {
    /// The pair's left site.
    Left,
    /// The pair's right site.
    Right,
}
