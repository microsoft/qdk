// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! [`QodecPlan`]: a qodec's layers, each assembled by a [`Design`], from which
//! fresh layers are built per shot.

use super::design::{Design, LayerBlueprint};
use qodec_runtime_model::{
    Adapter, Call, Fault, Isa, LayerBelow, Link, PlanError, QodecLayer, QodecLayers, QodecModel,
    Reply,
};
use std::sync::Arc;

/// The plan of a whole qodec: a blueprint per layer, from which
/// [`Self::instantiate`] builds fresh layers per shot.
///
/// It only assembles layers. To run a shot, stack them on a [`Runtime`](crate::Runtime)
/// over a bottom executor:
///
/// ```text
/// let model = qodec_runtime_reader::read(&qodec)?;
/// let plan = QodecPlan::new(&model, &design)?;
/// let mut shot = Runtime::new(plan.instantiate(), executor, plan.top(), plan.bottom());
/// ```
pub struct QodecPlan {
    blueprints: Vec<Box<dyn LayerBlueprint>>,
    top: Arc<Isa>,
    bottom: Arc<Isa>,
}

impl QodecPlan {
    /// Has `design` assemble every layer of `model`, top first.
    pub fn new(model: &QodecModel, design: &dyn Design) -> Result<Self, PlanError> {
        let blueprints = model
            .layers
            .iter()
            .enumerate()
            .map(|(k, layer)| {
                design
                    .layer(k, layer)
                    .map_err(|e| PlanError(format!("layer {k}: {e}")))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            blueprints,
            top: Arc::clone(&model.top),
            bottom: Arc::clone(&model.bottom),
        })
    }

    /// The top ISA, which the layers accept.
    #[must_use]
    pub fn top(&self) -> &Arc<Isa> {
        &self.top
    }

    /// The bottom ISA, which the layers emit.
    #[must_use]
    pub fn bottom(&self) -> &Arc<Isa> {
        &self.bottom
    }

    /// Fresh layers for one shot, chained top first. Each tags its faults
    /// with its index in the qodec. With no layers, the chain passes calls
    /// straight down.
    #[must_use]
    pub fn instantiate(&self) -> QodecLayers {
        let links = self
            .blueprints
            .iter()
            .enumerate()
            .map(
                |(index, blueprint)| -> Link<Vec<Call>, Vec<Reply>, Result<(), Fault>> {
                    Box::new(AtLayer {
                        index,
                        layer: blueprint.instantiate_layer(),
                    })
                },
            )
            .collect();
        QodecLayers::new(links)
    }
}

/// A qodec layer that tags its faults with its index in the qodec.
pub struct AtLayer<L> {
    /// The layer's index in the qodec, top first.
    pub index: usize,
    /// The layer.
    pub layer: L,
}

impl<L: QodecLayer> Adapter for AtLayer<L> {
    type Input = Vec<Call>;
    type Output = Vec<Reply>;
    type ReturnTy = Result<(), Fault>;
    type BelowInput = Vec<Call>;
    type BelowOutput = Vec<Reply>;
    type BelowReturnTy = Result<(), Fault>;

    fn adapt(
        &mut self,
        calls: Vec<Call>,
        output: &mut Vec<Reply>,
        below: &mut LayerBelow<'_>,
    ) -> Result<(), Fault> {
        self.layer
            .adapt(calls, output, below)
            .map_err(|fault| fault.at_layer(self.index))
    }
}

#[cfg(test)]
mod tests {
    use super::QodecPlan;
    use crate::{Design, FrameDecoding, Isa, LayerModel, QodecModel, TypeTable};
    use std::sync::{Arc, Mutex};

    #[test]
    fn designs_receive_layer_indices_and_can_be_reused() {
        let isa = |name: &str| {
            Arc::new(Isa {
                name: name.to_string(),
                types: TypeTable::new([("q".to_string(), 1)]),
                instructions: Vec::new(),
            })
        };
        let (a, b, c) = (isa("top"), isa("mid"), isa("bot"));
        let layer = |upper: &Arc<Isa>, lower: &Arc<Isa>| {
            Arc::new(LayerModel {
                upper: Arc::clone(upper),
                lower: Arc::clone(lower),
                codes: vec![None],
                gadgets: Vec::new(),
                gadget_of: Vec::new(),
            })
        };
        let model = QodecModel {
            layers: vec![layer(&a, &b), layer(&b, &c)],
            top: a,
            bottom: c,
        };
        let seen = Mutex::new(Vec::new());
        let design = |index: usize, lm: &Arc<LayerModel>| {
            seen.lock()
                .expect("unpoisoned")
                .push((index, lm.upper.name.clone()));
            FrameDecoding::layer(&FrameDecoding, index, lm)
        };
        QodecPlan::new(&model, &design).expect("first plan");
        QodecPlan::new(&model, &design).expect("reused design");
        assert_eq!(
            *seen.lock().expect("unpoisoned"),
            vec![
                (0, "top".to_string()),
                (1, "mid".to_string()),
                (0, "top".to_string()),
                (1, "mid".to_string()),
            ]
        );
    }
}
