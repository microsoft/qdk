// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata {
    operation Oracle_And(x : Qubit[], y : Qubit) : Unit is Adj + Ctl {
        // Y flips the target like X does, but adds a relative phase.
        Controlled Y(x, y);
    }
}
