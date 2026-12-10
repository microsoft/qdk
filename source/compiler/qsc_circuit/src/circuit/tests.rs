// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use super::*;
use expect_test::expect;

/// Converts a 2D grid of operations into a component grid.
///
/// # Arguments
///
/// * `operations` - A 2D vector of operations to be converted.
///
/// # Returns
///
/// A component grid representing the operations.
pub fn op_grid_to_comp_grid(operations: Vec<Vec<Operation>>) -> ComponentGrid {
    let mut component_grid = vec![];
    for col in operations {
        let column = ComponentColumn { components: col };
        component_grid.push(column);
    }
    component_grid
}

fn qubit(id: usize) -> Qubit {
    Qubit {
        id,
        num_results: 0,
        declarations: vec![],
    }
}

fn qubit_with_results(id: usize, num_results: usize) -> Qubit {
    Qubit {
        id,
        num_results,
        declarations: vec![],
    }
}

fn q_reg(id: usize) -> Register {
    Register::quantum(id)
}

fn c_reg(q_id: usize, c_id: usize) -> Register {
    Register::classical(q_id, c_id)
}

fn x_measurement(q_id: usize, c_id: usize) -> Operation {
    Operation::Measurement(Measurement {
        gate: "MX".to_string(),
        args: vec![],
        qubits: vec![Register::quantum(q_id)],
        results: vec![Register::classical(q_id, c_id)],
        children: vec![],
        metadata: None,
    })
}

fn y_measurement(q_id: usize, c_id: usize) -> Operation {
    Operation::Measurement(Measurement {
        gate: "MY".to_string(),
        args: vec![],
        qubits: vec![Register::quantum(q_id)],
        results: vec![Register::classical(q_id, c_id)],
        children: vec![],
        metadata: None,
    })
}

/// The circuits not conditionally render "M" to show as "MZ" if measurements in bases other than Z are present.
/// Thus, this is a helper function to render "MZ".
fn z_measurement(q_id: usize, c_id: usize) -> Operation {
    Operation::Measurement(Measurement {
        gate: "MZ".to_string(),
        args: vec![],
        qubits: vec![Register::quantum(q_id)],
        results: vec![Register::classical(q_id, c_id)],
        children: vec![],
        metadata: None,
    })
}

/// The circuits not conditionally render "M" to show as "MZ" if measurements in bases other than Z are present.
/// Thus, this is the original helper function to render "M".
fn measurement(q_id: usize, c_id: usize) -> Operation {
    Operation::Measurement(Measurement {
        gate: "M".to_string(),
        args: vec![],
        qubits: vec![Register::quantum(q_id)],
        results: vec![Register::classical(q_id, c_id)],
        children: vec![],
        metadata: None,
    })
}

fn mresetz_measurement(q_id: usize, c_id: usize) -> Operation {
    Operation::Measurement(Measurement {
        gate: "M".to_string(),
        args: vec![],
        qubits: vec![Register::quantum(q_id)],
        results: vec![Register::classical(q_id, c_id)],
        children: vec![],
        metadata: None,
    })
}

fn two_qubit_measurements(name: &str, q1_id: usize, q2_id: usize, c_id: usize) -> Operation {
    let r_id = if q1_id > q2_id { q1_id } else { q2_id };
    Operation::Measurement(Measurement {
        gate: name.to_string(),
        args: vec![],
        qubits: vec![Register::quantum(q1_id), Register::quantum(q2_id)],
        results: vec![Register::classical(r_id, c_id)],
        children: vec![],
        metadata: None,
    })
}

fn unitary(gate: &str, targets: Vec<Register>) -> Operation {
    Operation::Unitary(Unitary {
        gate: gate.to_string(),
        args: vec![],
        is_adjoint: false,
        controls: vec![],
        targets,
        children: vec![],
        metadata: None,
        is_conditional: false,
    })
}

fn ctl_unitary(gate: &str, targets: Vec<Register>, controls: Vec<Register>) -> Operation {
    Operation::Unitary(Unitary {
        gate: gate.to_string(),
        args: vec![],
        is_adjoint: false,
        controls: controls.into_iter().map(Into::into).collect(),
        targets,
        children: vec![],
        metadata: None,
        is_conditional: false,
    })
}

fn unitary_with_children(gate: &str, targets: Vec<Register>, children: ComponentGrid) -> Operation {
    Operation::Unitary(Unitary {
        gate: gate.to_string(),
        args: vec![],
        is_adjoint: false,
        controls: vec![],
        targets,
        children,
        metadata: None,
        is_conditional: false,
    })
}

fn ctl_unitary_with_children(
    gate: &str,
    targets: Vec<Register>,
    controls: Vec<Register>,
    children: ComponentGrid,
) -> Operation {
    Operation::Unitary(Unitary {
        gate: gate.to_string(),
        args: vec![],
        is_adjoint: false,
        controls: controls.into_iter().map(Into::into).collect(),
        targets,
        children,
        metadata: None,
        is_conditional: false,
    })
}

#[test]
fn deserialize_circuit() {
    let contents = r#"
{
  "qubits": [ { "id": 0 }, { "id": 1 } ],
  "componentGrid": [
    {
      "components": [
        { "kind": "unitary", "gate": "H", "targets": [{ "qubit": 0 }] },
        { "kind": "unitary", "gate": "X", "targets": [{ "qubit": 1 }] }
      ]
    },
    {
      "components": [
        { "kind": "unitary", "gate": "Z", "targets": [{ "qubit": 0 }] }
      ]
    },
    {
      "components": [
        { "kind": "unitary", "gate": "X", "targets": [{ "qubit": 1 }], "controls": [{ "qubit": 0 }] }
      ]
    }
  ]
}"#;

    let c = serde_json::from_str::<Circuit>(contents).expect("Was not able to deserialize");

    expect![[r#"
        q_0    ── H ──── Z ──── ● ──
        q_1    ── X ─────────── X ──
    "#]]
    .assert_eq(&c.to_string());
}

#[test]
fn empty() {
    let c = Circuit {
        qubits: vec![],
        component_grid: vec![],
    };
    expect![[""]].assert_eq(&c.to_string());
}

#[test]
fn no_gates() {
    let c = Circuit {
        qubits: vec![qubit(0), qubit(1)],
        component_grid: vec![],
    };

    expect![[r"
        q_0
        q_1
    "]]
    .assert_eq(&c.to_string());
}

#[test]
fn bell() {
    let operations = vec![
        unitary("H", vec![q_reg(0)]),
        ctl_unitary("X", vec![q_reg(1)], vec![q_reg(0)]),
        measurement(0, 0),
        measurement(1, 0),
    ];
    let qubits = vec![qubit_with_results(0, 1), qubit_with_results(1, 1)];
    let component_grid = operation_list_to_grid(operations, &qubits);
    let c = Circuit {
        qubits,
        component_grid,
    };

    expect![[r"
        q_0    ── H ──── ● ──── M ──
                         │      ╘═══
        q_1    ───────── X ──── M ──
                                ╘═══
    "]]
    .assert_eq(&c.to_string());
}

#[test]
fn control_classical() {
    let operations = vec![
        measurement(0, 0),
        ctl_unitary("X", vec![q_reg(2)], vec![c_reg(0, 0)]),
        ctl_unitary("X", vec![q_reg(2)], vec![q_reg(0)]),
    ];
    let qubits = vec![qubit_with_results(0, 1), qubit(1), qubit(2)];
    let component_grid = operation_list_to_grid(operations, &qubits);
    let c = Circuit {
        qubits,
        component_grid,
    };

    expect![[r"
        q_0    ── M ─────────── ● ──
                  ╘═════ ● ═════╪═══
        q_1    ──────────┼──────┼───
        q_2    ───────── X ──── X ──
    "]]
    .assert_eq(&c.to_string());
}

#[test]
fn two_measurements() {
    let operations = vec![measurement(0, 0), measurement(0, 1)];
    let qubits = vec![qubit_with_results(0, 2)];
    let component_grid = operation_list_to_grid(operations, &qubits);
    let c = Circuit {
        qubits,
        component_grid,
    };

    expect![[r"
        q_0    ── M ──── M ──
                  ╘══════╪═══
                         ╘═══
    "]]
    .assert_eq(&c.to_string());
}

#[test]
fn with_args() {
    let c = Circuit {
        qubits: vec![qubit(0)],
        component_grid: op_grid_to_comp_grid(vec![vec![Operation::Unitary(Unitary {
            gate: "rx".to_string(),
            args: vec!["1.5708".to_string()],
            is_adjoint: false,
            controls: vec![],
            targets: vec![Register::quantum(0)],
            is_conditional: false,
            children: vec![],
            metadata: None,
        })]]),
    };

    expect![[r"
        q_0    ─ rx(1.5708) ──
    "]]
    .assert_eq(&c.to_string());
}

#[test]
fn two_targets() {
    let c = Circuit {
        qubits: vec![qubit(0), qubit(1), qubit(2)],
        component_grid: op_grid_to_comp_grid(vec![vec![Operation::Unitary(Unitary {
            gate: "rzz".to_string(),
            args: vec!["1.0000".to_string()],
            is_adjoint: false,
            is_conditional: false,
            controls: vec![],
            targets: vec![Register::quantum(0), Register::quantum(2)],
            children: vec![],
            metadata: None,
        })]]),
    };

    expect![[r"
        q_0    ─ rzz(1.0000) ─
        q_1    ───────┆───────
        q_2    ─ rzz(1.0000) ─
    "]]
    .assert_eq(&c.to_string());
}

#[test]
fn respect_column_info() {
    let c = Circuit {
        qubits: vec![qubit(0), qubit(1)],
        component_grid: op_grid_to_comp_grid(vec![
            vec![unitary("X", vec![q_reg(0)])],
            vec![unitary("Y", vec![q_reg(0)]), unitary("S", vec![q_reg(1)])],
            vec![unitary("Z", vec![q_reg(0)])],
        ]),
    };

    expect![[r#"
        q_0    ── X ──── Y ──── Z ──
        q_1    ───────── S ─────────
    "#]]
    .assert_eq(&c.to_string());
}

#[test]
fn group_single_row() {
    let c = Circuit {
        qubits: vec![qubit(0), qubit_with_results(1, 1)],
        component_grid: vec![
            ComponentColumn {
                components: vec![unitary("H", vec![q_reg(0)])],
            },
            ComponentColumn {
                components: vec![unitary_with_children(
                    "group",
                    vec![q_reg(0)],
                    vec![ComponentColumn {
                        components: vec![unitary("X", vec![q_reg(0)])],
                    }],
                )],
            },
            ComponentColumn {
                components: vec![measurement(1, 0)],
            },
            ComponentColumn {
                components: vec![unitary("Z", vec![q_reg(0)])],
            },
        ],
    };

    expect![[r#"
        q_0    ── H ─── [ [group] ─── X ──── ] ─────────── Z ──
        q_1    ──────────────────────────────────── M ─────────
                                                    ╘══════════
    "#]]
    .assert_eq(&c.display_with_groups().to_string());
}

#[test]
fn group_multiple_rows() {
    let c = Circuit {
        qubits: vec![qubit(0), qubit_with_results(1, 1)],
        component_grid: vec![
            ComponentColumn {
                components: vec![unitary("H", vec![q_reg(0)])],
            },
            ComponentColumn {
                components: vec![unitary_with_children(
                    "group",
                    vec![q_reg(0), q_reg(1)],
                    vec![
                        ComponentColumn {
                            components: vec![unitary("X", vec![q_reg(0)])],
                        },
                        ComponentColumn {
                            components: vec![unitary("Y", vec![q_reg(1)])],
                        },
                    ],
                )],
            },
            ComponentColumn {
                components: vec![measurement(1, 0)],
            },
            ComponentColumn {
                components: vec![unitary("Z", vec![q_reg(0)])],
            },
        ],
    };

    expect![[r#"
        q_0    ── H ─── group[1] ─────────── Z ──
                            ┆
        q_1    ──────── group[1] ──── M ─────────
                                      ╘══════════

        [1] group:
            q_0    ── X ─────────
            q_1    ───────── Y ──

    "#]]
    .assert_eq(&c.display_with_groups().to_string());
}

#[test]
fn controlled_group() {
    let c = Circuit {
        qubits: vec![qubit_with_results(0, 1), qubit_with_results(1, 1)],
        component_grid: vec![
            ComponentColumn {
                components: vec![unitary("H", vec![q_reg(0)])],
            },
            ComponentColumn {
                components: vec![measurement(0, 0)],
            },
            ComponentColumn {
                components: vec![measurement(1, 0)],
            },
            ComponentColumn {
                components: vec![ctl_unitary_with_children(
                    "group",
                    vec![q_reg(0), q_reg(1)],
                    vec![q_reg(1)],
                    vec![ComponentColumn {
                        components: vec![unitary("X", vec![q_reg(0)])],
                    }],
                )],
            },
            ComponentColumn {
                components: vec![unitary("Z", vec![q_reg(0)])],
            },
        ],
    };

    expect![[r#"
        q_0    ── H ──── M ────────── group[1] ──── Z ──
                         ╘════════════════╪═════════════
        q_1    ──────────────── M ─────── ● ────────────
                                ╘═══════════════════════

        [1] group:
            q_0    ── X ──

            q_1    ───────

    "#]]
    .assert_eq(&c.display_with_groups().to_string());
}

#[test]
fn classical_controlled_group() {
    let c = Circuit {
        qubits: vec![qubit_with_results(0, 0), qubit_with_results(1, 1)],
        component_grid: vec![
            ComponentColumn {
                components: vec![unitary("H", vec![q_reg(0)])],
            },
            ComponentColumn {
                components: vec![measurement(1, 0)],
            },
            ComponentColumn {
                components: vec![ctl_unitary_with_children(
                    "group",
                    vec![q_reg(0), q_reg(1)],
                    vec![c_reg(1, 0)],
                    vec![
                        ComponentColumn {
                            components: vec![unitary("X", vec![q_reg(0)])],
                        },
                        ComponentColumn {
                            components: vec![unitary("Y", vec![q_reg(1)])],
                        },
                    ],
                )],
            },
            ComponentColumn {
                components: vec![unitary("Z", vec![q_reg(0)])],
            },
        ],
    };

    expect![[r#"
        q_0    ── H ────────── group[1] ──── Z ──
                                   │
        q_1    ───────── M ─── group[1] ─────────
                         ╘════════ ● ════════════

        [1] group:
            q_0    ── X ─────────
            q_1    ───────── Y ──

    "#]]
    .assert_eq(&c.display_with_groups().to_string());
}

#[test]
fn typescript_current_version_matches_rust() {
    let typescript_circuit = include_str!("../../../../npm/qsharp/src/data-structures/circuit.ts");
    let declaration = typescript_circuit
        .lines()
        .find(|line| {
            line.trim_start()
                .starts_with("export const CURRENT_VERSION")
        })
        .expect("TypeScript circuit schema should declare CURRENT_VERSION");
    let (_, value) = declaration
        .split_once('=')
        .expect("TypeScript CURRENT_VERSION should have a value");
    let typescript_current_version = value
        .trim()
        .trim_end_matches(';')
        .parse::<usize>()
        .expect("TypeScript CURRENT_VERSION should be an integer");

    assert_eq!(typescript_current_version, CURRENT_VERSION);
}

#[test]
fn diff_bases_measurements() {
    let operations = vec![
        z_measurement(0, 0),
        x_measurement(0, 1),
        y_measurement(0, 2),
    ];
    let qubits = vec![qubit_with_results(0, 3)];
    let component_grid = operation_list_to_grid(operations, &qubits);
    let c = Circuit {
        qubits,
        component_grid,
    };

    expect![[r"
        q_0    ─ MZ ─── MX ─── MY ──
                  ╘══════╪══════╪═══
                         ╘══════╪═══
                                ╘═══
    "]]
    .assert_eq(&c.to_string());
}

#[test]
fn only_z_mresetz_measurements() {
    let operations = vec![
        mresetz_measurement(0, 0),
        measurement(0, 1),
        mresetz_measurement(0, 2),
    ];
    let qubits = vec![qubit_with_results(0, 3)];
    let component_grid = operation_list_to_grid(operations, &qubits);
    let c = Circuit {
        qubits,
        component_grid,
    };

    expect![[r"
        q_0    ── M ──── M ──── M ──
                  ╘══════╪══════╪═══
                         ╘══════╪═══
                                ╘═══
    "]]
    .assert_eq(&c.to_string());
}

#[test]
fn joint_measurements_render_on_both_wires() {
    // Each joint measurement is drawn on both of its wires, with its one result on the lower wire.
    // `c_id` indexes the results of that lower wire.
    let operations = vec![
        two_qubit_measurements("MXX", 0, 1, 0),
        two_qubit_measurements("MYY", 0, 1, 1),
        two_qubit_measurements("MZZ", 1, 0, 2),
        two_qubit_measurements("MZY", 2, 0, 0),
        z_measurement(0, 0),
    ];
    let qubits = vec![
        qubit_with_results(0, 1),
        qubit_with_results(1, 3),
        qubit_with_results(2, 1),
    ];
    let component_grid = operation_list_to_grid(operations, &qubits);
    let c = Circuit {
        qubits,
        component_grid,
    };

    expect![[r#"
        q_0    ─ MXX ── MYY ── MZZ ── MZY ── MZ ──
                  │      │      │      │      ╘═══
        q_1    ─ MXX ── MYY ── MZZ ────┼──────────
                  ╘══════╪══════╪══════╪══════════
                         ╘══════╪══════╪══════════
                                ╘══════╪══════════
        q_2    ────────────────────── MZY ────────
                                       ╘══════════
    "#]]
    .assert_eq(&c.to_string());
}
