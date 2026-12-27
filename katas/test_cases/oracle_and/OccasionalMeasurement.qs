// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata {
    operation Oracle_And(x : Qubit[], y : Qubit) : Unit {
        // Measuring an input only on half of the calls is still wrong.
        use coin = Qubit();
        H(coin);
        if MResetZ(coin) == One {
            let _ = M(x[0]);
        }
        Controlled X(x, y);
    }
}
