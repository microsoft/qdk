// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import Std.Diagnostics.*;

import Main.*;

internal operation MatchLookupToStd(
    options : LookupOptions
) : Unit {
    let n = 3;
    let width = 4;
    let data = [[true, false, false, false], [false, true, false, false], [false, false, true, false], [false, false, false, false], [true, true, false, false], [false, true, true, false], [true, false, true, true], [true, true, true, true]];

    // Use adjoint Std.TableLookup.Select because this check takes adjoint of that.
    let equal = CheckOperationsAreEqual(
        n + width,
        qs => Lookup(options, data, qs[0..n-1], qs[n...]),
        qs => Adjoint Std.TableLookup.Select(data, qs[0..n-1], qs[n...])
    );
    Fact(equal, "Lookup should match Std.TableLookup.Select.");
}

internal operation MatchControlledLookupToMCX(
    options : LookupOptions
) : Unit {
    let n = 2;
    let width = 3;
    let data = [[true, false, false], [false, true, false], [false, false, true], [true, true, true]];


    // CheckOperationsAreEqual uses adjoint variant of the reference operation (seond operation).
    // Select from the standard library uses assumptions that the target is in zero state,
    // so its adjoint always returns target to zero state. So it won't work for CheckOperationsAreEqual directly.
    // Instead, we compare controlled Select to controlled LookupViaMCX, which works in all cases.
    let equal = CheckOperationsAreEqual(
        1 + n + width,
        qs => Controlled Lookup(
            [qs[0]],
            (options, data, qs[1..n], qs[n + 1...])
        ),
        qs => Controlled LookupViaMCX(
            [qs[0]],
            (data, qs[1..n], qs[n + 1...])
        )
    );
    Fact(equal, "Controlled Lookup should match controlled LookupViaMCX.");
}

internal operation TestOnAllAlgorithms(op : LookupOptions => Unit) : Unit {
    let algorithms = [
        DoStdLookup(),
        DoMCXLookup(),
        DoRecursiveSelectLookup(),
        DoPPLookup(),
        DoSplitPPLookup()
    ];
    for preferMbu in [true, false] {
        for algorithm in algorithms {
            let options = new LookupOptions {
                lookupAlgorithm = algorithm,
                unlookupAlgorithm = DoUnlookupViaLookup(),
                failOnLongData = false,
                failOnShortData = false,
                respectExcessiveAddress = false,
                preferMeasurementBasedUncomputation = preferMbu,
            };
            op(options);
        }
    }
}

@Test()
operation TestDefaultLookupMatchesStd() : Unit {
    MatchLookupToStd(DefaultLookupOptions());
}

@Test()
operation TestLookupMatchesStd() : Unit {
    TestOnAllAlgorithms(MatchLookupToStd);
}

@Test()
operation TestControlledLookupMatchesMCX() : Unit {
    TestOnAllAlgorithms(MatchControlledLookupToMCX);
}

@Test()
operation TestUnlookupAlgorithms() : Unit {
    let n = 3;
    let width = 4;
    let data = [
        [true, false, false, false],
        [false, true, false, false],
        [false, false, true, false],
        [false, false, false, false],
        [true, true, false, false],
        [false, true, true, false],
        [true, false, true, true],
        [true, true, true, true]
    ];
    let col0 = [true, false, false, false, true, false, true, true];
    let lookupAlgorithms = [
        DoStdLookup(),
        DoMCXLookup(),
        DoRecursiveSelectLookup(),
        DoPPLookup(),
        DoSplitPPLookup()
    ];
    let unlookupAlgorithms = [
        DoStdUnlookup(),
        DoUnlookupViaLookup(),
        DoMCXUnlookup(),
        DoPPUnlookup(),
        DoSplitPPUnlookup()
    ];

    use addr = Qubit[n];
    use target = Qubit[width];
    use phase = Qubit();

    for preferMbu in [true, false] {
        for lookupAlgo in lookupAlgorithms {
            for unlookupAlgo in unlookupAlgorithms {
                let options = new LookupOptions {
                    lookupAlgorithm = lookupAlgo,
                    unlookupAlgorithm = unlookupAlgo,
                    failOnLongData = true,
                    failOnShortData = true,
                    respectExcessiveAddress = false,
                    preferMeasurementBasedUncomputation = preferMbu,
                };

                ApplyToEach(H, addr);
                X(phase);
                H(phase);
                within {
                    Lookup(options, data, addr, target);
                } apply {
                    CNOT(target[0], phase);
                }
                H(phase);
                X(phase);
                Adjoint Multicontrolled.PhaseLookupViaMCX(col0, addr);
                ApplyToEach(H, addr);

                Fact(
                    CheckAllZero(addr + target + [phase]),
                    $"Unlookup failed for lookup={lookupAlgo}, unlookup={unlookupAlgo}, preferMbu={preferMbu}."
                );
            }
        }
    }
}

@Config(Unrestricted)
@Test()
operation TestLookupPreferMbuFalseHasNoMeasurements() : Unit {
    let n = 4;
    let width = 4;
    mutable data : Bool[][] = [];
    for i in 0..(1 <<< n) - 1 {
        data += [Std.Convert.IntAsBoolArray(i * 7 + 3 &&& 15, width)];
    }

    use addr = Qubit[n];
    use target = Qubit[width];

    for lookupAlgo in [DoPPLookup(), DoSplitPPLookup()] {
        let options = new LookupOptions {
            lookupAlgorithm = lookupAlgo,
            unlookupAlgorithm = DoUnlookupViaLookup(),
            failOnLongData = true,
            failOnShortData = true,
            respectExcessiveAddress = false,
            preferMeasurementBasedUncomputation = false,
        };

        StartCountingOperation(AND);
        StartCountingOperation(Adjoint AND);
        StartCountingOperation(Std.Measurement.MResetZ);
        StartCountingOperation(Std.Measurement.MResetX);
        within {
            Lookup(options, data, addr, target);
        } apply {
            // Uncompute via DoUnlookupViaLookup without measurements.
        }
        let andCount = StopCountingOperation(AND);
        let adjAndCount = StopCountingOperation(Adjoint AND);
        let mresetZCount = StopCountingOperation(Std.Measurement.MResetZ);
        let mresetXCount = StopCountingOperation(Std.Measurement.MResetX);

        Fact(andCount == 0, $"Expected 0 AND gates for algo={lookupAlgo} with preferMbu=false, got {andCount}.");
        Fact(adjAndCount == 0, $"Expected 0 Adjoint AND gates for algo={lookupAlgo} with preferMbu=false, got {adjAndCount}.");
        Fact(mresetZCount == 0, $"Expected 0 MResetZ calls for algo={lookupAlgo} with preferMbu=false, got {mresetZCount}.");
        Fact(mresetXCount == 0, $"Expected 0 MResetX calls for algo={lookupAlgo} with preferMbu=false, got {mresetXCount}.");
    }
}
