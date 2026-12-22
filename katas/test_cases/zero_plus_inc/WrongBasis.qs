// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata {
    import Std.Random.*;

    operation IsQubitZeroPlusOrInconclusive(q : Qubit) : Int {
        let basis = DrawRandomInt(0, 1);
        if basis == 0 {
            return M(q) == One ? 1 | -1;
        } else {
            // Incorrect: this should be H to measure in the Hadamard basis.
            X(q);
            return M(q) == One ? 0 | -1;
        }
    }
}
