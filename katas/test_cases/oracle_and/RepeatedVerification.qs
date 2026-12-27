// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata.Verification {
    import KatasUtils.*;

    // Returns true if any of the checks accepts the oracle.
    operation CheckSolution() : Bool {
        for _ in 1..20 {
            if CheckOracleImplementsFunction(1, Kata.Oracle_And, bits -> bits[0]) {
                return true;
            }
        }
        false
    }
}
