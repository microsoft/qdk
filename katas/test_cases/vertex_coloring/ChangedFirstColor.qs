// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata {
    operation Oracle_VertexColoring(V : Int, edges : (Int, Int)[], x : Qubit[], y : Qubit) : Unit {
        // This only changes the inputs when the target qubit starts in the |1⟩ state.
        CNOT(y, x[0]);

        use conflicts = Qubit[Length(edges)];
        within {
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
        } apply {
            ApplyControlledOnInt(0, X, conflicts, y);
        }
    }
}
