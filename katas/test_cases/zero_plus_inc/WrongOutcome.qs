// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata {
    import Std.Random.*;

    operation IsQubitZeroPlusOrInconclusive(q : Qubit) : Int {
        let basis = DrawRandomInt(0, 1);
        if basis == 0 {
            // Incorrect: Zero is also a possible outcome for |0⟩.
            return M(q) != One ? 1 | -1;
        } else {
            H(q);
            return M(q) == One ? 0 | -1;
        }
    }
}
