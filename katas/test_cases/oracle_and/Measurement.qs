// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

namespace Kata {
    operation Oracle_And(x : Qubit[], y : Qubit) : Unit {
        // Measuring the inputs collapses a superposition.
        if MeasureEachZ(x) == [One, size = Length(x)] {
            X(y);
        }
    }
}
