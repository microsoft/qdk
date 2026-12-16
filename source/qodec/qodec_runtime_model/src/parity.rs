// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Parity expressions over a gadget's [parity references], and the system of
//! XOR equations (linear equations over GF(2), the field of bits) that solves
//! them.
//!
//! [parity references]: https://github.com/microsoft/qdk-ec/blob/fabb5bd8b24615caff42163a2db9f14124cae925/qodec/docs/concepts/gadget.md#parity-equations-property-path-references

use rustc_hash::FxHashMap;
use std::ops::{BitXor, BitXorAssign};

/// A system of XOR equations `p == 0`, solved by incremental Gaussian
/// elimination.
///
/// `rows` is iterated in INSERTION order, and `add` only appends. Each new row
/// is reduced by all earlier rows, so no row contains an earlier pivot, and one
/// in-order pass of `reduce` eliminates every pivot. With any other order (e.g.
/// a sorted or hash map), `value` can be wrong and `Inconsistent` can be missed.
#[derive(Clone, Debug, Default)]
pub struct BinarySystem {
    /// `(pivot, reduced row)`. The pivot is the row's smallest variable.
    rows: Vec<(Var, Parity)>,
}

impl BinarySystem {
    /// An empty system.
    #[inline]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the equation `p == 0`. If it contradicts the earlier equations, it
    /// fails and leaves the system unchanged.
    #[inline]
    pub fn add(&mut self, p: Parity) -> Result<(), Inconsistent> {
        let q = self.reduce(p);
        if let Some(&pivot) = q.vars.first() {
            self.rows.push((pivot, q));
            Ok(())
        } else if q.constant {
            Err(Inconsistent)
        } else {
            Ok(())
        }
    }

    /// The value of `p`, if the system determines it.
    #[inline]
    #[must_use]
    pub fn value(&self, p: Parity) -> Option<bool> {
        let q = self.reduce(p);
        q.is_constant().then_some(q.constant)
    }

    /// Eliminates every pivot from `p`.
    #[inline]
    #[must_use]
    pub fn reduce(&self, mut p: Parity) -> Parity {
        for (pivot, row) in &self.rows {
            if p.contains(*pivot) {
                p ^= row;
            }
        }
        p
    }

    /// A satisfying assignment that sets every non-pivot variable to `false`.
    #[must_use]
    pub fn solution(&self) -> FxHashMap<Var, bool> {
        let mut values = FxHashMap::default();
        for &(pivot, ref row) in self.rows.iter().rev() {
            let value = row
                .vars()
                .iter()
                .filter(|&&v| v != pivot)
                .fold(row.constant, |acc, v| {
                    acc ^ values.get(v).copied().unwrap_or(false)
                });
            values.insert(pivot, value);
        }
        values
    }
}

/// The XOR of `vars` and `constant`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Parity {
    /// Sorted, without duplicates.
    vars: Vec<Var>,
    /// The constant term.
    pub constant: bool,
}

impl Parity {
    /// A constant parity.
    #[inline]
    #[must_use]
    pub fn constant(value: bool) -> Self {
        Self {
            vars: Vec::new(),
            constant: value,
        }
    }

    /// A single variable.
    #[inline]
    #[must_use]
    pub fn var(var: Var) -> Self {
        Self {
            vars: vec![var],
            constant: false,
        }
    }

    /// The variables, sorted and without duplicates.
    #[inline]
    #[must_use]
    pub fn vars(&self) -> &[Var] {
        &self.vars
    }

    /// Whether `var` is a term of this parity.
    #[inline]
    #[must_use]
    pub fn contains(&self, var: Var) -> bool {
        self.vars.binary_search(&var).is_ok()
    }

    /// Whether this parity has no variables.
    #[inline]
    #[must_use]
    pub fn is_constant(&self) -> bool {
        self.vars.is_empty()
    }
}

impl BitXorAssign for Parity {
    #[inline]
    fn bitxor_assign(&mut self, rhs: Parity) {
        *self ^= &rhs;
    }
}

impl BitXor for Parity {
    type Output = Parity;
    #[inline]
    fn bitxor(mut self, rhs: Parity) -> Parity {
        self ^= &rhs;
        self
    }
}

impl BitXor<&Parity> for Parity {
    type Output = Parity;
    #[inline]
    fn bitxor(mut self, rhs: &Parity) -> Parity {
        self ^= rhs;
        self
    }
}

impl BitXorAssign<&Parity> for Parity {
    #[inline]
    fn bitxor_assign(&mut self, rhs: &Parity) {
        if rhs.vars.is_empty() {
            self.constant ^= rhs.constant;
            return;
        }
        // Symmetric difference of two sorted lists.
        let mut merged = Vec::with_capacity(self.vars.len() + rhs.vars.len());
        let (mut i, mut j) = (0, 0);
        let (a, b) = (&self.vars, &rhs.vars);
        while i < a.len() && j < b.len() {
            match a[i].cmp(&b[j]) {
                std::cmp::Ordering::Less => {
                    merged.push(a[i]);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    merged.push(b[j]);
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
            }
        }
        merged.extend_from_slice(&a[i..]);
        merged.extend_from_slice(&b[j..]);
        self.vars = merged;
        self.constant ^= rhs.constant;
    }
}

/// A bit that a parity equation can reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Var {
    /// `circuit.readouts[i]`
    Rec(usize),
    /// `readouts[i]`
    Ro(usize),
    /// `in|out[e].stabilizers|x|z[k]`
    Enc {
        /// The boundary side.
        side: Side,
        /// The encoding entry on that side.
        e: usize,
        /// The kind of sign.
        basis: Basis,
        /// The index of the operator in the code's `stabilizers`, `x` or `z`
        /// list, chosen by `basis`.
        k: usize,
    },
}

/// The side of a gadget boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    /// `in[e]`
    In,
    /// `out[e]`
    Out,
}

/// The kind of sign of an encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Basis {
    /// A stabilizer generator sign.
    Stabilizers,
    /// A logical X sign.
    X,
    /// A logical Z sign.
    Z,
}

/// An equation added to a [`BinarySystem`] contradicts the earlier ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inconsistent;

#[cfg(test)]
mod tests {
    use super::{BinarySystem, Inconsistent, Parity, Var};

    #[test]
    fn binary_system_detects_inconsistency_with_insertion_order() {
        // A system that sorted its rows and pivoted on the largest variable would
        // wrongly accept {a⊕c=0, a⊕b=0, b=1, c=0}. Insertion order catches it.
        let (a, b, c) = (Var::Rec(0), Var::Rec(1), Var::Rec(2));
        let mut sys = BinarySystem::new();
        sys.add(Parity::var(a) ^ Parity::var(c)).expect("a ^ c = 0");
        sys.add(Parity::var(a) ^ Parity::var(b)).expect("a ^ b = 0");
        sys.add(Parity::var(b) ^ Parity::constant(true))
            .expect("b = 1");
        assert_eq!(sys.value(Parity::var(c)), Some(true));
        assert_eq!(sys.add(Parity::var(c)), Err(Inconsistent));
    }

    #[test]
    fn binary_system_reports_unknown_values() {
        let mut sys = BinarySystem::new();
        sys.add(Parity::var(Var::Rec(0)) ^ Parity::var(Var::Rec(1)))
            .expect("consistent");
        assert_eq!(sys.value(Parity::var(Var::Rec(0))), None);
        assert_eq!(
            sys.value(Parity::var(Var::Rec(0)) ^ Parity::var(Var::Rec(1))),
            Some(false)
        );
    }
}
