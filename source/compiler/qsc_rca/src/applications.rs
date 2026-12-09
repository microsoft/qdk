// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::{
    ApplicationGeneratorSet, ArrayParamApplication, ComputeKind, ElementParamApplication,
    ParamApplication, RuntimeFeatureFlags, ValueKind,
    common::{Local, LocalKind, LocalsLookup, initialize_locals_map},
    scaffolding::InternalPackageComputeProperties,
};
use qsc_data_structures::index_map::IndexMap;
use qsc_fir::{
    extensions::{InputParam, InputParamIndex},
    fir::{BlockId, ExprId, LocalVarId, StmtId},
    ty::Ty,
};
use rustc_hash::FxHashMap;

/// Builds a specialization's generators in parameter order. Each completed group's
/// scratch results are released before visiting the next group's variants.
#[derive(Debug)]
pub struct GeneratorSetsBuilder {
    application_instances: Vec<Vec<ApplicationInstance>>,
    current_group: usize,
    current_variant: usize,
    // Keep incomplete generators private while recursive analysis visits other specializations.
    generators: Vec<(ApplicationInstanceItem, ApplicationGeneratorSet)>,
    unresolved_callee_exprs: Vec<ExprId>,
}

impl GeneratorSetsBuilder {
    /// Creates a new builder.
    pub fn new(input_params: &Vec<InputParam>, controls: Option<&Local>, return_type: &Ty) -> Self {
        // Create a vector of vectors of application instances.
        // - The first element in the top-level vector represents the inherent variant. It always is a single-element
        //   vector.
        // - Each of the other elements in the top-level vector represent the variant(s) of each dynamic parameter
        //   application. For array parameters it is a three-element vector and for the parameters of any other type it
        //   is a two-element vector.
        let mut application_instances =
            Vec::<Vec<ApplicationInstance>>::with_capacity(input_params.len() + 1);

        // Insert the inherent application instance.
        application_instances.push(vec![ApplicationInstance::new(
            input_params,
            controls,
            return_type,
            None,
        )]);

        // Insert the application instances representing the dynamic variant(s) of each input parameter.
        for input_param in input_params {
            let input_param_variants = match input_param.ty {
                Ty::Array(_) => {
                    // For parameters of type array, three dynamic variants exist:
                    // - An array with static content and static size.
                    // - An array with dynamic content and static size.
                    // - An array with dynamic content and dynamic size.
                    let static_content_static_size = ApplicationInstance::new(
                        input_params,
                        controls,
                        return_type,
                        Some((
                            input_param.index,
                            ComputeKind::Dynamic {
                                runtime_features: RuntimeFeatureFlags::empty(),
                                value_kind: ValueKind::Constant,
                            },
                        )),
                    );
                    let dynamic_content_static_size = ApplicationInstance::new(
                        input_params,
                        controls,
                        return_type,
                        Some((
                            input_param.index,
                            ComputeKind::Dynamic {
                                runtime_features: RuntimeFeatureFlags::empty(),
                                value_kind: ValueKind::Variable,
                            },
                        )),
                    );
                    let dynamic_content_dynamic_size = ApplicationInstance::new(
                        input_params,
                        controls,
                        return_type,
                        Some((
                            input_param.index,
                            ComputeKind::Dynamic {
                                runtime_features: RuntimeFeatureFlags::UseOfDynamicallySizedArray,
                                value_kind: ValueKind::Variable,
                            },
                        )),
                    );
                    vec![
                        static_content_static_size,
                        dynamic_content_static_size,
                        dynamic_content_dynamic_size,
                    ]
                }
                _ => {
                    // For non-array params, we check against both dynamic constant and dynamic variable variants.
                    vec![
                        ApplicationInstance::new(
                            input_params,
                            controls,
                            return_type,
                            Some((
                                input_param.index,
                                ComputeKind::Dynamic {
                                    runtime_features: RuntimeFeatureFlags::empty(),
                                    value_kind: ValueKind::Constant,
                                },
                            )),
                        ),
                        ApplicationInstance::new(
                            input_params,
                            controls,
                            return_type,
                            Some((
                                input_param.index,
                                ComputeKind::Dynamic {
                                    runtime_features: RuntimeFeatureFlags::empty(),
                                    value_kind: ValueKind::Variable,
                                },
                            )),
                        ),
                    ]
                }
            };
            application_instances.push(input_param_variants);
        }

        Self {
            application_instances,
            current_group: 0,
            current_variant: 0,
            generators: Vec::new(),
            unresolved_callee_exprs: Vec::new(),
        }
    }

    pub fn advance_current_application_instance(&mut self, main_block: BlockId) -> bool {
        if self.current_variant + 1 < self.application_instances[self.current_group].len() {
            self.current_variant += 1;
        } else if self.current_group + 1 < self.application_instances.len() {
            if self.current_group == 0 {
                // A node may be revisited. Seed one row per node with its last compute kind.
                let arity = self.application_instances.len() - 1;
                let inherent: FxHashMap<_, _> = self.inherent_items(Some(main_block)).collect();
                self.generators = inherent
                    .into_iter()
                    .map(|(item, kind)| {
                        (
                            item,
                            ApplicationGeneratorSet {
                                inherent: kind,
                                dynamic_param_applications: Vec::with_capacity(arity),
                            },
                        )
                    })
                    .collect();
            } else {
                self.finish_parameter(Some(main_block));
            }
            self.current_group += 1;
            self.current_variant = 0;
        } else {
            return false;
        }
        true
    }

    pub fn get_current_application_instance(&self) -> &ApplicationInstance {
        &self.application_instances[self.current_group][self.current_variant]
    }

    pub fn get_current_application_instance_mut(&mut self) -> &mut ApplicationInstance {
        &mut self.application_instances[self.current_group][self.current_variant]
    }

    /// Saves the contents of the builder to the package compute properties data structure.
    /// If a main block ID is provided, also returns the specialization's generator, including explicit returns.
    pub fn save_to_package_compute_properties(
        mut self,
        package_compute_properties: &mut InternalPackageComputeProperties,
        main_block: Option<BlockId>,
    ) -> Option<ApplicationGeneratorSet> {
        let arity = self.application_instances.len() - 1;
        let mut specialization = None;
        let mut publish = |item, generator: ApplicationGeneratorSet| {
            debug_assert_eq!(generator.dynamic_param_applications.len(), arity);
            match item {
                ApplicationInstanceItem::Block(id) => {
                    package_compute_properties.blocks.insert(id, generator);
                }
                ApplicationInstanceItem::Stmt(id) => {
                    package_compute_properties.stmts.insert(id, generator);
                }
                ApplicationInstanceItem::Expr(id) => {
                    package_compute_properties.exprs.insert(id, generator);
                }
                ApplicationInstanceItem::Specialization => specialization = Some(generator),
            }
        };
        if arity == 0 {
            // No columns to append: publish in visit order so later visits replace earlier ones.
            for (item, inherent) in self.inherent_items(main_block) {
                publish(
                    item,
                    ApplicationGeneratorSet {
                        inherent,
                        dynamic_param_applications: Vec::new(),
                    },
                );
            }
        } else {
            self.finish_parameter(main_block);
            for (item, generator) in self.generators {
                publish(item, generator);
            }
        }
        package_compute_properties
            .unresolved_callee_exprs
            .extend(self.unresolved_callee_exprs);
        specialization
    }

    fn inherent_items(
        &mut self,
        main_block: Option<BlockId>,
    ) -> impl Iterator<Item = (ApplicationInstanceItem, ComputeKind)> {
        let mut inherent = self.application_instances[0]
            .pop()
            .expect("expected an inherent application");
        self.unresolved_callee_exprs = std::mem::take(&mut inherent.unresolved_callee_exprs);
        inherent.into_items(main_block)
    }

    fn finish_parameter(&mut self, main_block: Option<BlockId>) {
        let group = std::mem::take(&mut self.application_instances[self.current_group]);
        let variants: Vec<FxHashMap<_, _>> = group
            .into_iter()
            .map(|variant| variant.into_items(main_block).collect())
            .collect();
        for (item, generator) in &mut self.generators {
            let application = match &variants[..] {
                [constant, variable] => ParamApplication::Element(ElementParamApplication {
                    constant: constant[item],
                    variable: variable[item],
                }),
                [constant_content, static_size, dynamic_size] => {
                    ParamApplication::Array(ArrayParamApplication {
                        constant_content: constant_content[item],
                        static_size: static_size[item],
                        dynamic_size: dynamic_size[item],
                    })
                }
                _ => unreachable!("expected two scalar or three array variants"),
            };
            generator.dynamic_param_applications.push(application);
        }
    }
}

/// An instance of a callable application.
#[derive(Debug, Default)]
pub struct ApplicationInstance {
    /// A map of locals with their associated compute kind.
    pub locals_map: LocalsComputeKindMap,
    /// The currently active dynamic scopes in the application instance.
    pub active_dynamic_scopes: Vec<ExprId>,
    /// The return expressions throughout the application instance.
    /// The first ID in the tuple represents the return expression itself.
    /// The second ID in the tuple represents the returned value expression.
    pub return_expressions: Vec<(ExprId, ExprId)>,
    /// The return type of the application instance.
    return_type: Ty,
    /// The compute kind of the blocks related to the application instance.
    blocks: Vec<(BlockId, ComputeKind)>,
    /// The compute kind of the statements related to the application instance.
    stmts: Vec<(StmtId, ComputeKind)>,
    /// The compute kind of the expressions related to the application instance.
    exprs: Vec<(ExprId, ComputeKind)>,
    pub unresolved_callee_exprs: Vec<ExprId>,
}

// Default starting capacities for the per-callable application instance data structures.
const INITIAL_BLOCKS_CAPACITY: usize = 10;
const INITIAL_STMTS_CAPACITY: usize = 50;
const INITIAL_EXPRS_CAPACITY: usize = 100;

impl ApplicationInstance {
    fn find_expr_compute_kind(&self, id: ExprId) -> Option<&ComputeKind> {
        self.exprs
            .iter()
            .rev()
            .find(|(expr_id, _)| *expr_id == id)
            .map(|(_, compute_kind)| compute_kind)
    }

    pub(crate) fn get_expr_compute_kind(&self, id: ExprId) -> &ComputeKind {
        self.find_expr_compute_kind(id)
            .expect("expression compute kind should exist in application instance")
    }

    pub(crate) fn insert_block_compute_kind(&mut self, id: BlockId, value: ComputeKind) {
        self.blocks.push((id, value));
    }

    pub(crate) fn reset_block_compute_kind(&mut self, id: BlockId) {
        self.blocks.retain(|(block_id, _)| *block_id != id);
    }

    pub(crate) fn insert_expr_compute_kind(&mut self, id: ExprId, value: ComputeKind) {
        self.exprs.push((id, value));
    }

    pub(crate) fn reset_expr_compute_kind(&mut self, id: ExprId) {
        self.exprs.retain(|(expr_id, _)| *expr_id != id);
    }

    pub(crate) fn insert_stmt_compute_kind(&mut self, id: StmtId, value: ComputeKind) {
        self.stmts.push((id, value));
    }

    pub(crate) fn reset_stmt_compute_kind(&mut self, id: StmtId) {
        self.stmts.retain(|(stmt_id, _)| *stmt_id != id);
    }

    fn new(
        input_params: &Vec<InputParam>,
        controls: Option<&Local>,
        return_type: &Ty,
        dynamic_param: Option<(InputParamIndex, ComputeKind)>,
    ) -> Self {
        // Initialize the locals map with the specialization controls (if any).
        let mut locals_map = LocalsComputeKindMap::default();
        if let Some(controls) = controls {
            // Controls compute properties are handled at the call expression, so just use dynamic compute kind with
            // no runtime features and constant value kind here.
            let compute_kind = ComputeKind::Dynamic {
                runtime_features: RuntimeFeatureFlags::empty(),
                value_kind: ValueKind::Constant,
            };
            locals_map.insert(
                controls.var,
                LocalComputeKind {
                    local: controls.clone(),
                    compute_kind,
                },
            );
        }

        let mut unprocessed_locals_map = initialize_locals_map(input_params);
        for (local_var_id, local) in unprocessed_locals_map.drain() {
            let LocalKind::InputParam(input_param_index) = local.kind else {
                panic!("only input parameters are expected");
            };

            // If a dynamic application is provided, set the compute kind associated to the parameter accordingly.
            let mut compute_kind = ComputeKind::Static;
            if let Some((dynamic_param_index, dynamic_param_compute_kind)) = dynamic_param
                && input_param_index == dynamic_param_index
            {
                compute_kind = dynamic_param_compute_kind;
            }

            locals_map.insert(
                local_var_id,
                LocalComputeKind {
                    local,
                    compute_kind,
                },
            );
        }
        Self {
            locals_map,
            active_dynamic_scopes: Vec::new(),
            return_expressions: Vec::new(),
            return_type: return_type.clone(),
            blocks: Vec::with_capacity(INITIAL_BLOCKS_CAPACITY),
            stmts: Vec::with_capacity(INITIAL_STMTS_CAPACITY),
            exprs: Vec::with_capacity(INITIAL_EXPRS_CAPACITY),
            unresolved_callee_exprs: Vec::new(),
        }
    }

    fn return_value_kind(&self) -> Option<ValueKind> {
        // Determine the value kind of the application instance by going through each return expression aggregating
        // their value kind (if any).
        let mut value_kinds = Vec::new();
        for &(return_expr_id, returned_value_expr_id) in &self.return_expressions {
            let return_expr_compute_kind = self.get_expr_compute_kind(return_expr_id);

            // There are two scenarios in which a value kind is considered, and both of them only happen if the return
            // expression is dynamic.
            if let ComputeKind::Dynamic {
                runtime_features, ..
            } = return_expr_compute_kind
            {
                let return_value_kind = if runtime_features
                    .contains(RuntimeFeatureFlags::ReturnWithinDynamicScope)
                {
                    // The return expression happens within a dynamic scope so the value kind is variable.
                    ValueKind::new_variable_from_type(&self.return_type)
                } else {
                    // What we actually want here is the value kind of the returned value expression.
                    let returned_value_expr_compute_kind =
                        self.get_expr_compute_kind(returned_value_expr_id);
                    let ComputeKind::Dynamic { value_kind, .. } = returned_value_expr_compute_kind
                    else {
                        panic!("returned value expression is expected to be dynamic");
                    };
                    *value_kind
                };
                value_kinds.push(return_value_kind);
            }
        }

        // An application instance does not always have a value kind, only when there is at least one dynamic return
        // expression.
        if value_kinds.is_empty() {
            None
        } else {
            let initial_value_kind = ValueKind::Constant;
            let value_kind = value_kinds.iter().fold(
                initial_value_kind,
                |aggregated_value_kind, return_value_kind| {
                    aggregated_value_kind.aggregate(*return_value_kind)
                },
            );
            Some(value_kind)
        }
    }

    fn into_items(
        self,
        main_block: Option<BlockId>,
    ) -> impl Iterator<Item = (ApplicationInstanceItem, ComputeKind)> {
        let specialization = main_block.map(|id| {
            let (_, mut kind) = *self
                .blocks
                .iter()
                .rev()
                .find(|(block, _)| *block == id)
                .expect("main block compute kind should exist");
            if let Some(value_kind) = self.return_value_kind() {
                kind.aggregate_value_kind(value_kind);
            }
            (ApplicationInstanceItem::Specialization, kind)
        });
        self.blocks
            .into_iter()
            .map(|(id, kind)| (ApplicationInstanceItem::Block(id), kind))
            .chain(
                self.stmts
                    .into_iter()
                    .map(|(id, kind)| (ApplicationInstanceItem::Stmt(id), kind)),
            )
            .chain(
                self.exprs
                    .into_iter()
                    .map(|(id, kind)| (ApplicationInstanceItem::Expr(id), kind)),
            )
            .chain(specialization)
    }
}

#[derive(Debug, Default, Clone)]
pub struct LocalsComputeKindMap(IndexMap<LocalVarId, LocalComputeKind>);

impl LocalsLookup for LocalsComputeKindMap {
    fn find(&self, local_var_id: LocalVarId) -> Option<&Local> {
        self.0
            .get(local_var_id)
            .map(|local_compute_kind| &local_compute_kind.local)
    }
}

impl LocalsComputeKindMap {
    pub fn has_same_compute_kinds(&self, other: &Self) -> bool {
        self.0.iter().count() == other.0.iter().count()
            && self.0.iter().all(|(local_var_id, local)| {
                other
                    .find_local_compute_kind(local_var_id)
                    .is_some_and(|other_local| local.compute_kind == other_local.compute_kind)
            })
    }

    pub fn aggregate_compute_kind(&mut self, local_var_id: LocalVarId, delta: ComputeKind) {
        let local_compute_kind = self
            .0
            .get_mut(local_var_id)
            .expect("local compute kind does not exist");
        local_compute_kind.compute_kind.aggregate(delta);
    }

    pub fn find_local_compute_kind(&self, local_var_id: LocalVarId) -> Option<&LocalComputeKind> {
        self.0.get(local_var_id)
    }

    pub fn insert(&mut self, local_var_id: LocalVarId, value: LocalComputeKind) {
        self.0.insert(local_var_id, value);
    }
}

#[derive(Debug, Clone)]
pub struct LocalComputeKind {
    pub local: Local,
    pub compute_kind: ComputeKind,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum ApplicationInstanceItem {
    Block(BlockId),
    Expr(ExprId),
    Stmt(StmtId),
    /// The main block's compute kind, including value kinds from explicit returns.
    Specialization,
}
