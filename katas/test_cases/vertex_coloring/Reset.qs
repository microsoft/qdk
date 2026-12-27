// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata {
    operation Oracle_VertexColoring(V : Int, edges : (Int, Int)[], x : Qubit[], y : Qubit) : Unit {
        use conflicts = Qubit[Length(edges)];
        for i in 0..Length(edges) - 1 {
            let (start, end) = edges[i];
            let (x0, x1) = (x[2 * start..2 * start + 1], x[2 * end..2 * end + 1]);
            within {
                CNOT(x0[0], x1[0]);
                CNOT(x0[1], x1[1]);
            } apply {
                ApplyControlledOnInt(0, X, x1, conflicts[i]);
            }
        }
        ApplyControlledOnInt(0, X, conflicts, y);

        // Resetting the helper qubits instead of uncomputing them collapses a superposition.
        ResetAll(conflicts);
    }
}
