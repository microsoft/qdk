// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

//! Integration test for a custom decoder built on `deq_runtime`'s MWPM decoder.

use deq_runtime::{
    decoder::{
        blackbox_decoder::{DecodingHypergraph, Hyperedge},
        mwpm_decoder::MwpmDecoderInstance,
        thread_pooling::{DecodeRequest, DecoderInstance},
    },
    misc::{bit_vector, validation},
};
use qodec::Qodec;
use qodec_runtime::{
    Backend, BasicReadout, Blueprint, Call, Decode, FrameDecoder, FrameDecoderPlan, FrameDecoding,
    GadgetEncoderPlan, GadgetModel, Isa, LayerBlueprint, LayerModel, Never, OwnedParam, Passive,
    PlanError, QodecPlan, Record, RecordLayout, Stack, Status, from_fn,
    parity::{Basis, Parity, Side, Var},
    runtime,
};
use smallvec::SmallVec;
use std::{path::PathBuf, sync::Arc};

fn mwpm_config() -> serde_json::Value {
    serde_json::json!({})
}

struct DeqPlan {
    records: Arc<RecordLayout>,
    frame: FrameDecoderPlan,
    gadgets: Arc<Vec<Option<DeqGadget>>>,
}

struct DeqGadget {
    detectors: Vec<Parity>,
    errors: Vec<usize>,
    hypergraph: DecodingHypergraph,
}

impl DeqPlan {
    fn new(layer: &LayerModel) -> Result<Self, PlanError> {
        let gadgets = layer
            .gadgets
            .iter()
            .map(|gp| {
                DeqGadget::new(gp).map_err(|e| PlanError(format!("gadget `{}`: {e}", gp.name)))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            records: Arc::new(RecordLayout::plan(layer)),
            frame: FrameDecoderPlan::plan(layer)?,
            gadgets: Arc::new(gadgets),
        })
    }
}

impl DeqGadget {
    fn new(gp: &GadgetModel) -> Result<Option<Self>, String> {
        let mut detectors = Vec::new();
        for parity in &gp.checks {
            let detects = parity.vars().iter().all(|v| {
                matches!(
                    v,
                    Var::Rec(_)
                        | Var::Enc {
                            side: Side::In,
                            basis: Basis::Stabilizers,
                            ..
                        }
                )
            });
            if detects {
                detectors.push(parity.clone());
            }
        }
        if detectors.is_empty() {
            return Ok(None);
        }

        let mut errors = Vec::new();
        let mut hyperedges = Vec::new();
        for i in 0..gp.record_len {
            let vertices: Vec<u64> = (0..detectors.len())
                .filter(|&d| detectors[d].contains(Var::Rec(i)))
                .map(|d| u64::try_from(d).expect("small index"))
                .collect();
            if !vertices.is_empty() {
                errors.push(i);
                hyperedges.push(Hyperedge {
                    vertices,
                    probability: 0.01,
                    observable_flips: None,
                });
            }
        }
        let hypergraph = DecodingHypergraph {
            vertex_num: u64::try_from(detectors.len()).expect("small count"),
            hyperedges,
        };
        validation::validate_hypergraph(&hypergraph)?;
        MwpmDecoderInstance::validate_hypergraph(&hypergraph, &mwpm_config())?;
        Ok(Some(Self {
            detectors,
            errors,
            hypergraph,
        }))
    }
}

impl Blueprint for DeqPlan {
    type Instance = Passive<DeqDecoder>;

    fn instantiate(&self) -> Self::Instance {
        Passive::new(
            Arc::clone(&self.records),
            DeqDecoder {
                gadgets: Arc::clone(&self.gadgets),
                solvers: self.gadgets.iter().map(|_| None).collect(),
                frame: self.frame.decoder(),
            },
        )
    }
}

struct DeqDecoder {
    gadgets: Arc<Vec<Option<DeqGadget>>>,
    solvers: Vec<Option<MwpmDecoderInstance>>,
    frame: FrameDecoder,
}

impl Decode for DeqDecoder {
    fn decode(&mut self, record: &Record) -> BasicReadout {
        let Some(inv) = &record.invocation else {
            return self.frame.decode(record);
        };
        let gadgets = Arc::clone(&self.gadgets);
        let index = inv.gadget.0;
        let (Some(Some(gadget)), Some(mut bits)) = (
            gadgets.get(index),
            record.bits.iter().copied().collect::<Option<Vec<bool>>>(),
        ) else {
            return self.frame.decode(record);
        };

        let defects: Vec<u64> = (0..gadget.detectors.len())
            .filter(|&d| {
                let detector = &gadget.detectors[d];
                detector
                    .vars()
                    .iter()
                    .fold(detector.constant, |fired, v| match v {
                        Var::Rec(i) => fired ^ bits[*i],
                        _ => fired,
                    })
            })
            .map(|d| u64::try_from(d).expect("small index"))
            .collect();
        let syndrome = bit_vector::from_sparse_indices(gadget.hypergraph.vertex_num, &defects);
        let solver = self.solvers[index]
            .get_or_insert_with(|| MwpmDecoderInstance::new(&gadget.hypergraph, &mwpm_config()));
        let correction = solver
            .decode(DecodeRequest {
                syndrome: &syndrome,
                decoder_seed: None,
                reweights: &[],
                loss: None,
            })
            .expect("deq decodes");
        for h in correction.subgraph {
            bits[gadget.errors[usize::try_from(h).expect("small index")]] ^= true;
        }
        let corrected = Record {
            bits: bits.into_iter().map(Some).collect(),
            ..record.clone()
        };
        self.frame.decode(&corrected)
    }
}

fn call(isa: &Isa, mnemonic: &str, block: u64) -> Call {
    let instruction_id = isa
        .instructions
        .iter()
        .position(|i| i.mnemonic == mnemonic)
        .expect("declared");
    Call {
        instruction_id,
        parameters: SmallVec::from_iter([OwnedParam::Block(block)]),
    }
}

#[test]
fn deq_corrects_a_bit_flip_that_the_frame_decoder_misses() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../examples/repetition3/repetition3.qodec.yaml");
    let qodec = Qodec::load(path).expect("loads");
    let model = qodec_runtime_reader::read(&qodec).expect("reads");
    let deq_design =
        |_index: usize, layer: &Arc<LayerModel>| -> Result<Box<dyn LayerBlueprint>, PlanError> {
            Ok(Box::new(Stack::new(
                DeqPlan::new(layer)?,
                GadgetEncoderPlan::<Never>::plan(layer)?,
            )))
        };
    let with_deq = QodecPlan::new(&model, &deq_design).expect("plans with deq");
    let frame_only = QodecPlan::new(&model, &FrameDecoding).expect("plans with frame");

    let top = with_deq.top();
    let bottom = Arc::clone(with_deq.bottom());
    let m_id = bottom
        .instructions
        .iter()
        .position(|i| i.mnemonic == "M")
        .expect("M exists");
    let program = [call(top, "prepare_z", 0), call(top, "measure_z", 0)];

    let noisy_sim = |flipped_qubit: u64| {
        from_fn(
            move |calls: Vec<Call>| -> Result<Vec<BasicReadout>, String> {
                let results = calls
                    .into_iter()
                    .filter(|c| c.instruction_id == m_id)
                    .map(|c| {
                        let hit = c.parameters.first() == Some(&OwnedParam::Block(flipped_qubit));
                        BasicReadout::new(&[Some(hit)], &[], Status::default())
                    })
                    .collect();
                Ok(results)
            },
        )
    };

    for qubit in 0..3 {
        let results = runtime(&with_deq, noisy_sim(qubit))
            .execute(&program[..])
            .expect("runs");
        assert_eq!(
            results[0].outcomes,
            vec![Some(false)],
            "flip on qubit {qubit}"
        );
        assert_eq!(results[0].status, Status::default());
    }

    let results = runtime(&frame_only, noisy_sim(0))
        .execute(&program[..])
        .expect("runs");
    assert_eq!(results[0].outcomes, vec![Some(true)]);
}
