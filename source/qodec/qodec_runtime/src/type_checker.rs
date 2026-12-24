// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`TypeChecker`]: a layer that rejects ill-typed batches before they reach a
//! runtime.

use super::{
    executor::{Adapter, Executor},
    isa::Isa,
    protocol::{BasicReadout, Call, Fault},
    runtime::QodecRuntimeError,
};
use rustc_hash::FxHashMap;
use std::{marker::PhantomData, sync::Arc};

/// Rejects a batch of top-ISA calls, with nothing run, if one of its calls is
/// ill-typed: an input operand that is not a live block of the type its
/// instruction declares. Compose it on a [`Runtime`](crate::Runtime), which
/// would otherwise lose the shot over such a call.
///
/// ```text
///   │ Vec<Call>   top ISA        ▲ Vec<BasicReadout>   Result<(), QodecRuntimeError<E>>
///  ┌▼────────────────────────────┴┐
///  │ TypeChecker<E>               │  live blocks: label → block type
///  │                              │  ill-typed batch: Rejected, nothing below
///  └┬────────────────────────────▲┘
///   │ Vec<Call>   well typed     │ the same
///   ▼ a runtime
/// ```
///
/// It tracks blocks from the `in` and `out` operands the top ISA declares, and
/// knows nothing of gadgets: a call it accepts may still fail below, for
/// example when its argument for a `pauli` parameter is not a Pauli.
pub struct TypeChecker<E> {
    isa: Arc<Isa>,
    /// Live blocks: label → block type.
    live: FxHashMap<u64, usize>,
    error: PhantomData<fn() -> E>,
}

/// What each change to the live blocks replaced, to undo a batch.
type Undo = Vec<(u64, Option<usize>)>;

impl<E> TypeChecker<E> {
    /// A checker for `isa`, with no live block.
    #[must_use]
    pub fn new(isa: &Arc<Isa>) -> Self {
        Self {
            isa: Arc::clone(isa),
            live: FxHashMap::default(),
            error: PhantomData,
        }
    }

    /// The type of the live block `label`, if any.
    #[must_use]
    pub fn live_type(&self, label: u64) -> Option<&str> {
        self.live
            .get(&label)
            .map(|&t| self.isa.types.names[t].as_str())
    }

    /// Checks `calls` in order, each against the blocks the earlier ones left
    /// live. If all pass, keeps their effect on the live blocks; otherwise
    /// keeps nothing and explains the first failure.
    pub fn check(&mut self, calls: &[Call]) -> Result<(), String> {
        self.apply_all(calls).map(drop)
    }

    /// Like [`Self::check`], returning how to undo the batch.
    fn apply_all(&mut self, calls: &[Call]) -> Result<Undo, String> {
        let mut undo = Undo::new();
        for call in calls {
            if let Err(e) = self.apply(call, &mut undo) {
                self.undo(undo);
                return Err(e);
            }
        }
        Ok(undo)
    }

    /// Checks one call, and applies its effect: its inputs end, and its
    /// outputs become live with their declared types.
    fn apply(&mut self, call: &Call, undo: &mut Undo) -> Result<(), String> {
        let isa = Arc::clone(&self.isa);
        let parsed = isa.parse_call(call.instruction_id, &call.parameters)?;
        let instruction = &isa.instructions[parsed.index];
        let known: FxHashMap<u64, usize> = parsed
            .operands
            .iter()
            .filter_map(|l| self.live.get(l).map(|&t| (*l, t)))
            .collect();
        let (ins, outs) = instruction.bind(&isa.types, &parsed.operands, &known)?;
        if let Some(input) = ins.iter().find(|b| !self.live.contains_key(&b.label)) {
            return Err(format!("block {} is not live", input.label));
        }
        for input in &ins {
            undo.push((input.label, self.live.remove(&input.label)));
        }
        for output in outs {
            undo.push((
                output.label,
                self.live.insert(output.label, output.block_type),
            ));
        }
        Ok(())
    }

    fn undo(&mut self, undo: Undo) {
        for (label, previous) in undo.into_iter().rev() {
            match previous {
                Some(block_type) => self.live.insert(label, block_type),
                None => self.live.remove(&label),
            };
        }
    }
}

impl<E> Adapter for TypeChecker<E> {
    type Input = Vec<Call>;
    type Output = Vec<BasicReadout>;
    type ReturnTy = Result<(), QodecRuntimeError<E>>;
    type BelowInput = Vec<Call>;
    type BelowOutput = Vec<BasicReadout>;
    type BelowReturnTy = Result<(), QodecRuntimeError<E>>;

    fn adapt(
        &mut self,
        calls: Vec<Call>,
        output: &mut Vec<BasicReadout>,
        below: &mut dyn Executor<
            Input = Vec<Call>,
            Output = Vec<BasicReadout>,
            ReturnTy = Self::BelowReturnTy,
        >,
    ) -> Self::ReturnTy {
        let undo = self
            .apply_all(&calls)
            .map_err(|e| QodecRuntimeError::Rejected(Fault::invalid(e).at_layer(0)))?;
        let result = below.execute(calls, output);
        // The batch did not run below either: forget it here too.
        if let Err(QodecRuntimeError::Rejected(_)) = result {
            self.undo(undo);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::TypeChecker;
    use crate::{
        BasicReadout, Call, Executor, Fault, Isa, Operand, OwnedParam, QodecRuntimeError,
        Signature, TypeTable, compose, from_fn,
    };
    use std::sync::Arc;

    #[test]
    fn type_checkers_track_live_blocks_and_undo_rejected_batches() {
        let types = TypeTable::new([("a".to_string(), 1), ("b".to_string(), 1)]);
        let op = |t| Operand {
            block: t,
            variadic: false,
        };
        let sig = |inputs: Vec<Operand>, outputs: Vec<Operand>| Signature {
            mnemonic: "test".to_string(),
            inputs,
            outputs,
            ..Signature::default()
        };
        let isa = Arc::new(Isa {
            name: "two types".to_string(),
            types,
            instructions: vec![
                sig(vec![], vec![op(0)]),
                sig(vec![op(1)], vec![op(1)]),
                sig(vec![op(0)], vec![]),
            ],
        });
        let call = |id, block| Call {
            instruction_id: id,
            parameters: [OwnedParam::Block(block)].into_iter().collect(),
        };
        let mut checker = TypeChecker::<String>::new(&isa);
        checker.check(&[call(0, 7)]).expect("prepares an `a`");
        assert_eq!(checker.live_type(7), Some("a"));

        let err = checker.check(&[call(1, 7)]).expect_err("7 is not a `b`");
        assert_eq!(err, "operand has type `a`, expected `b`");

        // The last call fails, so the earlier ones are undone too.
        let err = checker
            .check(&[call(2, 7), call(0, 8), call(1, 8)])
            .expect_err("8 is not a `b`");
        assert_eq!(err, "operand has type `a`, expected `b`");
        assert_eq!(checker.live_type(7), Some("a"));
        assert_eq!(checker.live_type(8), None);

        checker.check(&[call(2, 7)]).expect("measures 7");
        assert_eq!(checker.live_type(7), None);

        // A batch the runtime below rejects did not run: the checker forgets it.
        let reject = from_fn(
            |_: Vec<Call>, _: &mut Vec<BasicReadout>| -> Result<(), QodecRuntimeError<String>> {
                Err(QodecRuntimeError::Rejected(Fault::invalid("no")))
            },
        );
        let mut over_rejecting = compose(checker, reject);
        over_rejecting
            .execute(vec![call(0, 9)], &mut Vec::new())
            .expect_err("rejected below");
        assert_eq!(over_rejecting.a.live_type(9), None);
    }
}
