// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata.Verification {
    import KatasUtils.*;
    import Std.Arithmetic.IncByI;
    import Std.Diagnostics.CheckAllZero;

    // Checks an oracle that measures an input only on every 16th call, so a single comparison accepts it.
    // Counting the calls, instead of choosing them at random, makes the result the same on every run.
    operation CheckSolution() : Bool {
        use calls = Qubit[4];
        let oracle = (x, y) => {
            IncByI(1, calls);
            if CheckAllZero(calls) {
                let _ = M(x[0]);
            }
            CNOT(x[0], y);
        };
        let isCorrect = CheckOracleImplementsFunction(1, oracle, bits -> bits[0]);
        ResetAll(calls);
        isCorrect
    }
}
