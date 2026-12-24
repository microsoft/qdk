// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::{Block, Error, Gate, Operation, Permutation};
use rustc_hash::FxHashMap;

// An output is the maximum of input depths plus the corresponding offsets.
// Missing rows are identities. At the root all input depths are zero.
type Row = FxHashMap<u64, u64>;
type Rows = FxHashMap<u64, Row>;

fn merge(row: &mut Row, inputs: &Rows, q: u64, cost: u64, root: bool) -> Result<(), Error> {
    if let Some(deps) = inputs.get(&q) {
        for (&source, &depth) in deps {
            let value = row.entry(source).or_default();
            *value = (*value).max(depth.checked_add(cost).ok_or(Error::TraceOverflow)?);
        }
    } else {
        let value = row.entry(if root { 0 } else { q }).or_default();
        *value = (*value).max(cost);
    }
    Ok(())
}

fn compose(step: &Rows, before: &Rows, root: bool) -> Result<Rows, Error> {
    let mut result = Rows::default();
    for (&out, deps) in step {
        let row = result.entry(out).or_default();
        for (&q, &cost) in deps {
            merge(row, before, q, cost, root)?;
        }
    }
    Ok(result)
}

/// Compose the body in iteration-relative coordinates and restore physical labels on exit.
fn repeat(
    rows: &mut Rows,
    mut step: Rows,
    count: u64,
    root: bool,
    perm: Option<&Permutation>,
) -> Result<(), Error> {
    if let Some(p) = perm {
        // Input q of the next iteration reads output p(q) of this one.
        // A moved slot can be idle for this metric (e.g. memory for PSSPC).
        for &(q, _) in &p.0 {
            step.entry(q).or_insert_with(|| Row::from_iter([(q, 0)]));
        }
        step = step
            .keys()
            .map(|&q| (q, step[&p.apply(q)].clone()))
            .collect();
    }
    // Compose powers of the block rather than walking every iteration.
    let mut n = count;
    while n > 0 {
        if n & 1 != 0 {
            rows.extend(compose(&step, rows, root)?);
        }
        n >>= 1;
        if n > 0 {
            step = compose(&step, &step, false)?;
        }
    }
    restore_labels(rows, perm, count);
    Ok(())
}

/// Return the final iteration-relative clocks to their original wire coordinates.
fn restore_labels(rows: &mut Rows, perm: Option<&Permutation>, count: u64) {
    if let Some(p) = perm {
        let moved: Vec<_> = p
            .power(count)
            .0
            .into_iter()
            .map(|(src, dst)| (dst, rows.remove(&src).expect("moved slot has a row")))
            .collect();
        rows.extend(moved);
    }
}

/// A clock can decrease under renaming. Reject that transient before subtracting.
fn uniform_shifts(
    gates: &[&Gate],
    moved: &[(u64, u64)],
    depths: &FxHashMap<u64, u64>,
    previous: &FxHashMap<u64, u64>,
    cost: &mut impl FnMut(&Gate, u64) -> Result<Option<u64>, Error>,
) -> Result<bool, Error> {
    for &(a, b) in moved {
        let Some(shift) = depths[&a].checked_sub(previous[&a]) else {
            return Ok(false);
        };
        if depths[&b].checked_sub(previous[&b]) != Some(shift) {
            return Ok(false);
        }
    }
    for &g in gates {
        if g.qubits.len() > 1 && cost(g, 0)?.is_some() {
            let mut shifts = g.qubits.iter().map(|q| depths[q] - previous[q]);
            let shift = shifts.next().expect("multiple operands");
            if shifts.any(|d| d != shift) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

impl Block {
    // Store one pass, never the outer repetitions. Bound the extra work
    // from inner loops; larger bodies use exact symbolic composition.
    fn probe_body<'a>(&'a self, gates: &mut Vec<&'a Gate>, extra: &mut usize) -> bool {
        for op in &self.operations {
            match op {
                Operation::GateOperation(g) => gates.push(g),
                Operation::MappedBlockOperation(..) => return false,
                Operation::BlockOperation(b) if b.repetitions != 0 => {
                    let start = gates.len();
                    if !b.probe_body(gates, extra) {
                        return false;
                    }
                    let end = gates.len();
                    if end == start {
                        continue;
                    }
                    let Ok(copies) = usize::try_from(b.repetitions - 1) else {
                        return false;
                    };
                    if copies > *extra / (end - start) {
                        return false;
                    }
                    *extra -= copies * (end - start);
                    for _ in 0..copies {
                        gates.extend_from_within(start..end);
                    }
                }
                Operation::BlockOperation(_) => {}
            }
        }
        true
    }

    /// Extrapolate only when both gate dependencies and wire renaming preserve each shift.
    fn try_uniform_shift(
        &self,
        rows: &mut Rows,
        cost: &mut impl FnMut(&Gate, u64) -> Result<Option<u64>, Error>,
        perm: Option<&Permutation>,
    ) -> Result<bool, Error> {
        let mut gates = Vec::new();
        let mut extra = 65_536;
        if !self.probe_body(&mut gates, &mut extra) {
            return Ok(false);
        }
        let mut depths = FxHashMap::default();
        let mut previous = FxHashMap::default();
        let mut active = None;
        let mut next = Vec::new();
        // Allow a dependency to travel across several iterations, but never
        // let probing scale with an arbitrarily large repetition count.
        let mut remaining = self.repetitions;
        let mut probes = 0;
        loop {
            previous.clone_from(&depths);
            for &g in &gates {
                // Probe dependencies without charging the gates again.
                let Some(duration) = cost(g, 0)? else {
                    continue;
                };
                let mut depth = 0;
                for &q in &g.qubits {
                    depth = depth.max(
                        *depths
                            .entry(q)
                            .or_insert_with(|| rows.get(&q).map_or(0, |row| row[&0])),
                    );
                }
                let end = depth.checked_add(duration).ok_or(Error::TraceOverflow)?;
                for &q in &g.qubits {
                    depths.insert(q, end);
                }
            }
            // The first pass identifies exactly the operands that carry clocks for this metric.
            // Preserve incoming depths on initially idle members of those cycles only.
            if remaining == self.repetitions
                && let Some(p) = perm
            {
                let cycles = p.active_cycles(depths.keys().copied().collect());
                for &(q, _) in &cycles.0 {
                    depths
                        .entry(q)
                        .or_insert_with(|| rows.get(&q).map_or(0, |row| row[&0]));
                }
                active = Some(cycles);
            }
            let moved = active.as_ref().map_or(&[][..], |p| p.0.as_slice());
            // Read all sources before replacing any destination, as in `repeat`.
            next.extend(moved.iter().map(|&(_, src)| depths[&src]));
            for (&(dst, _), value) in moved.iter().zip(next.drain(..)) {
                depths.insert(dst, value);
            }
            remaining -= 1;
            if remaining == self.repetitions - 1 && !depths.is_empty() {
                probes = depths.len().min(1_048_576 / (gates.len() + moved.len()));
                continue;
            }
            if remaining == 0 {
                break;
            }
            // Max and addition commute with a uniform shift. Independent groups
            // can advance at different rates if no gate joins unequal shifts.
            if uniform_shifts(&gates, moved, &depths, &previous, cost)? {
                break;
            }
            if probes == 0 {
                return Ok(false);
            }
            probes -= 1;
        }
        for g in gates {
            cost(g, self.repetitions)?;
        }
        for (q, end) in depths {
            let extra = if remaining == 0 {
                0
            } else {
                (end - previous[&q])
                    .checked_mul(remaining)
                    .ok_or(Error::TraceOverflow)?
            };
            rows.entry(q)
                .or_default()
                .insert(0, end.checked_add(extra).ok_or(Error::TraceOverflow)?);
        }
        restore_labels(rows, active.as_ref(), self.repetitions);
        Ok(true)
    }

    pub(super) fn mapped_depth(
        &self,
        cost: &mut impl FnMut(&Gate, u64) -> Result<Option<u64>, Error>,
    ) -> Result<u64, Error> {
        let mut rows = Rows::default();
        self.advance(&mut rows, 1, true, cost, None)?;
        Ok(rows
            .values()
            .flat_map(|r| r.values())
            .copied()
            .max()
            .unwrap_or(0))
    }

    fn advance(
        &self,
        rows: &mut Rows,
        mult: u64,
        root: bool,
        cost: &mut impl FnMut(&Gate, u64) -> Result<Option<u64>, Error>,
        perm: Option<&Permutation>,
    ) -> Result<(), Error> {
        match self.repetitions {
            0 => Ok(()),
            1 => self.advance_body(rows, mult, root, cost),
            n => {
                if !self.executes_gates() || (root && self.try_uniform_shift(rows, cost, perm)?) {
                    return Ok(());
                }
                let mut step = Rows::default();
                self.advance_body(
                    &mut step,
                    mult.checked_mul(n).ok_or(Error::TraceOverflow)?,
                    false,
                    cost,
                )?;
                repeat(rows, step, n, root, perm)
            }
        }
    }

    fn advance_body(
        &self,
        rows: &mut Rows,
        mult: u64,
        root: bool,
        cost: &mut impl FnMut(&Gate, u64) -> Result<Option<u64>, Error>,
    ) -> Result<(), Error> {
        for op in &self.operations {
            match op {
                Operation::GateOperation(g) => {
                    let Some(duration) = cost(g, mult)? else {
                        continue;
                    };
                    let mut row = Row::default();
                    for &q in &g.qubits {
                        merge(&mut row, rows, q, duration, root)?;
                    }
                    for &q in &g.qubits {
                        rows.entry(q).or_default().clone_from(&row);
                    }
                }
                Operation::BlockOperation(b) => b.advance(rows, mult, root, cost, None)?,
                Operation::MappedBlockOperation(b, p) => {
                    b.advance(rows, mult, root, cost, Some(p))?;
                }
            }
        }
        Ok(())
    }
}
