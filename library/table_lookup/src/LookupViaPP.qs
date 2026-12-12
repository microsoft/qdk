// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

import Std.Arrays.*;
import Std.Diagnostics.*;

import Utils.*;
import PowerProducts.*;

/// # Summary
/// Normalizes table lookup data to cover `2^addressSize` rows, each of length `targetSize`.
/// Longer data is truncated, shorter data is padded with `false` rows, and unequal row lengths fail.
internal function NormalizeLookupData(
    data : Bool[][],
    addressSize : Int,
    targetSize : Int
) : Bool[][] {
    Fact(addressSize >= 0, "Address size must be non-negative.");
    Fact(targetSize >= 0, "Target size must be non-negative.");
    let addressableSpace = 1 <<< addressSize;
    let dataLength = Length(data);
    let normalized = if addressableSpace < dataLength {
        data[...addressableSpace - 1]
    } elif addressableSpace > dataLength {
        Padded(-addressableSpace, Repeated(false, targetSize), data)
    } else {
        data
    };
    for row in normalized {
        Fact(
            Length(row) == targetSize,
            $"Data vector length {Length(row)} must match target size {targetSize}."
        );
    }
    normalized
}

/// # Summary
/// Performs table lookup using power products without register split.
///
/// # Description
/// Table lookup is preformed using power products constructed from the address qubits.
/// Data is processed using Fast Mobius Transform to fit power products structure.
/// Longer data is ignored, shorter data is padded with false values.
/// Little-endian format is used throughout.
/// This version uses O(2^n) auxiliary qubits for n address qubits.
///
/// # Reference
/// 1. [arXiv:2505.15917](https://arxiv.org/abs/2505.15917)
///    "How to factor 2048 bit RSA integers with less than a million noisy qubits"
///    by Craig Gidney, May 2025. Section A.4.
operation LookupViaPP(
    data : Bool[][],
    address : Qubit[],
    target : Qubit[]
) : Unit {
    LookupViaPPWithUncompute(true, data, address, target);
}

/// # Summary
/// Performs table lookup using power products without register split, configuring
/// whether power products use measurement-based uncomputation (`AND`) or unitary `CCNOT`.
internal operation LookupViaPPWithUncompute(
    preferMeasurementBasedUncomputation : Bool,
    data : Bool[][],
    address : Qubit[],
    target : Qubit[]
) : Unit {
    let addressSize = Length(address);
    let targetSize = Length(target);
    let normalizedData = NormalizeLookupData(data, addressSize, targetSize);

    if targetSize == 0 {
        return ();
    }
    if addressSize == 0 {
        ApplyPauliFromBitString(PauliX, true, normalizedData[0], target);
        return ();
    }

    // Allocate auxiliary qubits.
    use auxQubits = Qubit[GetAuxCountForPP(addressSize)];

    // Construct power products.
    let products = ConstructPowerProductsWithMode(
        preferMeasurementBasedUncomputation,
        address,
        auxQubits
    );

    ApplyFlipsWithUncompute(
        preferMeasurementBasedUncomputation,
        normalizedData,
        products,
        [],
        target
    );

    // Undo power products.
    DestructPowerProductsWithMode(preferMeasurementBasedUncomputation, products);
}

/// # Summary
/// Performs table lookup using power products and register split.
///
/// # Description
/// Table lookup is preformed using power products constructed from the address qubits.
/// Data is processed using Fast Mobius Transform to fit power products structure.
/// Longer data is ignored, shorter data is padded with false values.
/// Little-endian format is used throughout. Address register is split into two halves.
/// This version uses O(2^(n/2)) auxiliary qubits for n address qubits.
///
/// # Reference
/// 1. [arXiv:2505.15917](https://arxiv.org/abs/2505.15917)
///    "How to factor 2048 bit RSA integers with less than a million noisy qubits"
///    by Craig Gidney, May 2025. Section A.4.
operation LookupViaSplitPP(
    data : Bool[][],
    address : Qubit[],
    target : Qubit[]
) : Unit {
    LookupViaSplitPPWithUncompute(true, data, address, target);
}

/// # Summary
/// Performs table lookup using power products and register split, configuring
/// whether `AND` measurement-based uncomputation or unitary `CCNOT` uncomputation is used.
internal operation LookupViaSplitPPWithUncompute(
    preferMeasurementBasedUncomputation : Bool,
    data : Bool[][],
    address : Qubit[],
    target : Qubit[]
) : Unit {
    let addressSize = Length(address);
    let targetSize = Length(target);
    let normalizedData = NormalizeLookupData(data, addressSize, targetSize);

    if targetSize == 0 {
        return ();
    }
    if addressSize == 0 {
        ApplyPauliFromBitString(PauliX, true, normalizedData[0], target);
        return ();
    }

    let n1 = addressSize >>> 1; // Number of qubits in the first half
    let n2 = addressSize - n1; // Number of qubits in the second half
    let h1 = address[...n1 - 1]; // Note that h1 will be empty if addressSize == 1
    let h2 = address[n1...];

    // Allocate auxiliary qubits.
    use auxQubits1 = Qubit[GetAuxCountForPP(n1)];
    use auxQubits2 = Qubit[GetAuxCountForPP(n2)];

    // Construct power products for both halves.
    let products1 = ConstructPowerProductsWithMode(
        preferMeasurementBasedUncomputation,
        h1,
        auxQubits1
    );
    let products2 = ConstructPowerProductsWithMode(
        preferMeasurementBasedUncomputation,
        h2,
        auxQubits2
    );

    ApplyFlipsWithUncompute(
        preferMeasurementBasedUncomputation,
        normalizedData,
        products1,
        products2,
        target
    );

    // Undo power products of both halves.
    DestructPowerProductsWithMode(preferMeasurementBasedUncomputation, products1);
    DestructPowerProductsWithMode(preferMeasurementBasedUncomputation, products2);
}

/// # Summary
/// Precomputes the Fast Möbius Transform of each target bit column.
internal function ComputeFlipMatrix(
    data : Bool[][],
    total : Int,
    width : Int
) : Bool[][] {
    mutable flips : Bool[][] = [];
    for bitIndex in 0..width - 1 {
        mutable sourceData = Repeated(false, total);
        for addrIdx in 0..total - 1 {
            sourceData[addrIdx] = data[addrIdx][bitIndex];
        }
        flips += [FastMobiusTransform(sourceData)];
    }
    flips
}

/// # Summary
/// Checks whether any cross-product pair `(row, col)` affects at least `threshold` target bits.
internal function NeedsSharedCrossAncilla(
    flips : Bool[][],
    m1 : Int,
    m2 : Int,
    width : Int,
    threshold : Int
) : Bool {
    if m1 <= 1 or m2 <= 1 or width < threshold {
        return false;
    }
    for row in 0..m2 - 2 {
        let rowOffset = (row + 1) * m1;
        for col in 0..m1 - 2 {
            let flatIdx = rowOffset + col + 1;
            mutable count = 0;
            for bitIndex in 0..width - 1 {
                if flips[bitIndex][flatIdx] {
                    count += 1;
                    if count >= threshold {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// # Summary
/// Applies single-half power-product CNOT flips for one half of the split address.
internal operation ApplySingleHalfFlips(
    flips : Bool[][],
    products : Qubit[],
    stride : Int,
    target : Qubit[]
) : Unit {
    let width = Length(target);
    for idx in IndexRange(products) {
        let flatIdx = (idx + 1) * stride;
        let control = products[idx];
        for bitIndex in 0..width - 1 {
            if flips[bitIndex][flatIdx] {
                CNOT(control, target[bitIndex]);
            }
        }
    }
}

/// # Summary
/// Applies cross-product terms between `products2` and `products1`, sharing a single
/// reusable auxiliary qubit for multi-target fanout whenever `count >= threshold`.
internal operation ApplyCrossFlips(
    preferMeasurementBasedUncomputation : Bool,
    flips : Bool[][],
    products1 : Qubit[],
    products2 : Qubit[],
    target : Qubit[],
    threshold : Int,
    tmpQubits : Qubit[]
) : Unit {
    let m1 = Length(products1) + 1;
    let m2 = Length(products2) + 1;
    let width = Length(target);

    for row in 0..m2 - 2 {
        let rowOffset = (row + 1) * m1;
        let p2 = products2[row];
        for col in 0..m1 - 2 {
            let flatIdx = rowOffset + col + 1;
            mutable count = 0;
            mutable firstBit = -1;
            mutable secondBit = -1;
            for bitIndex in 0..width - 1 {
                if flips[bitIndex][flatIdx] {
                    if count == 0 {
                        firstBit = bitIndex;
                    } elif count == 1 {
                        secondBit = bitIndex;
                    }
                    count += 1;
                }
            }

            if count == 1 {
                CCNOT(p2, products1[col], target[firstBit]);
            } elif count == 2 and not preferMeasurementBasedUncomputation {
                CCNOT(p2, products1[col], target[firstBit]);
                CCNOT(p2, products1[col], target[secondBit]);
            } elif count >= threshold {
                let tmp = tmpQubits[0];
                within {
                    if preferMeasurementBasedUncomputation {
                        AND(p2, products1[col], tmp);
                    } else {
                        CCNOT(p2, products1[col], tmp);
                    }
                } apply {
                    for bitIndex in 0..width - 1 {
                        if flips[bitIndex][flatIdx] {
                            CNOT(tmp, target[bitIndex]);
                        }
                    }
                }
            }
        }
    }
}

/// # Summary
/// Applies flips to the target register based on the data and power products.
operation ApplyFlips(
    data : Bool[][],
    products1 : Qubit[],
    products2 : Qubit[],
    target : Qubit[]
) : Unit {
    ApplyFlipsWithUncompute(true, data, products1, products2, target);
}

/// # Summary
/// Applies flips to the target register based on the data and power products,
/// sharing at most one reusable auxiliary qubit across multi-target cross-product terms.
internal operation ApplyFlipsWithUncompute(
    preferMeasurementBasedUncomputation : Bool,
    data : Bool[][],
    products1 : Qubit[],
    products2 : Qubit[],
    target : Qubit[]
) : Unit {
    let m1 = Length(products1) + 1;
    let m2 = Length(products2) + 1;
    let total = m1 * m2;
    let width = Length(target);
    Fact(m1 &&& m1 - 1 == 0, "Length + 1 of products1 must be a power of 2.");
    Fact(m2 &&& m2 - 1 == 0, "Length + 1 of products2 must be a power of 2.");
    Fact(Length(data) == total, $"Data length {Length(data)} must match {total}.");
    for row in data {
        Fact(Length(row) == width, $"Data vector length {Length(row)} must match target size {width}.");
    }
    if width == 0 {
        return ();
    }

    let flips = ComputeFlipMatrix(data, total, width);

    // Apply X to target[bitIndex] if the empty product (index 0) is set.
    for bitIndex in 0..width - 1 {
        if flips[bitIndex][0] {
            X(target[bitIndex]);
        }
    }

    // Apply half-only CNOTs without cross-product CCZ gates.
    ApplySingleHalfFlips(flips, products2, m1, target);
    ApplySingleHalfFlips(flips, products1, 1, target);

    // Apply cross-product terms between halves, allocating at most one shared ancilla.
    if m1 > 1 and m2 > 1 {
        let threshold = preferMeasurementBasedUncomputation ? 2 | 3;
        if NeedsSharedCrossAncilla(flips, m1, m2, width, threshold) {
            use tmp = Qubit();
            ApplyCrossFlips(
                preferMeasurementBasedUncomputation,
                flips,
                products1,
                products2,
                target,
                threshold,
                [tmp]
            );
        } else {
            ApplyCrossFlips(
                preferMeasurementBasedUncomputation,
                flips,
                products1,
                products2,
                target,
                threshold,
                []
            );
        }
    }
}

// =============================
// Tests

@Test()
operation CheckLookupViaPP() : Unit {
    let n = 3;
    let data = [[true, false, false], [false, true, false], [false, false, true], [false, false, false], [true, true, false], [false, true, true], [true, false, true], [true, true, true]];

    use addr = Qubit[n];
    use target = Qubit[3];

    // Check that data at all indices is looked up correctly.
    for i in IndexRange(data) {
        ApplyXorInPlace(i, addr);
        LookupViaPP(data, addr, target);

        ApplyPauliFromBitString(PauliX, true, data[i], target);
        let zero = CheckAllZero(target);
        Fact(zero, $"Target should match {data[i]} at index {i}.");
        ResetAll(addr);
    }
}

@Test()
operation CheckLookupViaPPShorterData() : Unit {
    let n = 3;
    let width = 3;
    let data = [[true, false, false], [false, true, false], [false, false, true]];

    use addr = Qubit[n];
    use target = Qubit[width];

    // Check that shorter data at all indices is looked up correctly.
    for i in 0..2^n-1 {
        ApplyXorInPlace(i, addr);
        LookupViaPP(data, addr, target);

        mutable expected_data = [false, false, false];
        if i < Length(data) {
            ApplyPauliFromBitString(PauliX, true, data[i], target);
            set expected_data = data[i];
        } else {
            // For out-of-bounds indices, target should remain |0...0⟩.
        }
        let zero = CheckAllZero(target);
        Fact(zero, $"Target should match {expected_data} at index {i}.");
        ResetAll(addr);
    }
}

@Test()
operation CheckLookupViaPPLongerData() : Unit {
    let n = 2;
    let width = 3;
    let data = [[true, false, false], [false, true, false], [false, false, true], [false, false, false], [true, true, false], [false, true, true], [true, true, true]];

    use addr = Qubit[n];
    use target = Qubit[width];

    // Check that longer data at all available indices is looked up correctly.
    for i in 0..2^n-1 {
        ApplyXorInPlace(i, addr);
        LookupViaPP(data, addr, target);

        ApplyPauliFromBitString(PauliX, true, data[i], target);
        let zero = CheckAllZero(target);
        Fact(zero, $"Target should match {data[i]} at index {i}.");
        ResetAll(addr);
    }
}

@Test()
operation TestLookupViaPPMatchesStd() : Unit {
    let n = 3;
    let width = 4;
    let data = [[true, false, false, false], [false, true, false, false], [false, false, true, false], [false, false, false, false], [true, true, false, false], [false, true, true, false], [true, false, true, true], [true, true, true, true]];

    // Use adjoint Std.TableLookup.Select because this check takes adjoint of that.
    let equal = CheckOperationsAreEqual(
        n + width,
        qs => LookupViaPP(data, qs[0..n-1], qs[n...]),
        qs => Adjoint Std.TableLookup.Select(data, qs[0..n-1], qs[n...])
    );
    Fact(equal, "LookupViaPP should match Std.TableLookup.Select.");
}

@Test()
operation CheckLookupViaSplitPP() : Unit {
    let n = 3;
    let data = [[true, false, false], [false, true, false], [false, false, true], [false, false, false], [true, true, false], [false, true, true], [true, false, true], [true, true, true]];

    use addr = Qubit[n];
    use target = Qubit[3];

    // Check that data at all indices is looked up correctly.
    for i in IndexRange(data) {
        ApplyXorInPlace(i, addr);
        LookupViaSplitPP(data, addr, target);

        ApplyPauliFromBitString(PauliX, true, data[i], target);
        let zero = CheckAllZero(target);
        Fact(zero, $"Target should match {data[i]} at index {i}.");
        ResetAll(addr);
    }
}

@Test()
operation CheckLookupViaSplitPPShorterData() : Unit {
    let n = 3;
    let width = 3;
    let data = [[true, false, false], [false, true, false], [false, false, true]];

    use addr = Qubit[n];
    use target = Qubit[width];

    // Check that shorter data at all indices is looked up correctly.
    for i in 0..2^n-1 {
        ApplyXorInPlace(i, addr);
        LookupViaSplitPP(data, addr, target);

        mutable expected_data = [false, false, false];
        if i < Length(data) {
            ApplyPauliFromBitString(PauliX, true, data[i], target);
            set expected_data = data[i];
        } else {
            // For out-of-bounds indices, target should remain |0...0⟩.
        }
        let zero = CheckAllZero(target);
        Fact(zero, $"Target should match {expected_data} at index {i}.");
        ResetAll(addr);
    }
}

@Test()
operation CheckLookupViaSplitPPLongerData() : Unit {
    let n = 2;
    let width = 3;
    let data = [[true, false, false], [false, true, false], [false, false, true], [false, false, false], [true, true, false], [false, true, true], [true, true, true]];

    use addr = Qubit[n];
    use target = Qubit[width];

    // Check that longer data at all available indices is looked up correctly.
    for i in 0..2^n-1 {
        ApplyXorInPlace(i, addr);
        LookupViaSplitPP(data, addr, target);

        ApplyPauliFromBitString(PauliX, true, data[i], target);
        let zero = CheckAllZero(target);
        Fact(zero, $"Target should match {data[i]} at index {i}.");
        ResetAll(addr);
    }
}

@Test()
operation TestLookupViaSplitPPMatchesStd() : Unit {
    let n = 3;
    let width = 4;
    let data = [[true, false, false, false], [false, true, false, false], [false, false, true, false], [false, false, false, false], [true, true, false, false], [false, true, true, false], [true, false, true, true], [true, true, true, true]];

    // Use adjoint Std.TableLookup.Select because this check takes adjoint of that.
    let equal = CheckOperationsAreEqual(
        n + width,
        qs => LookupViaSplitPP(data, qs[0..n-1], qs[n...]),
        qs => Adjoint Std.TableLookup.Select(data, qs[0..n-1], qs[n...])
    );
    Fact(equal, "LookupViaSplitPP should match Std.TableLookup.Select.");
}

internal function BuildDeterministicTable(rows : Int, width : Int) : Bool[][] {
    mutable table : Bool[][] = [];
    for row in 0..rows - 1 {
        mutable bits = Repeated(false, width);
        for bit in 0..width - 1 {
            let low = row &&& 7;
            let high = row >>> 3;
            bits[bit] = (low * (high + bit + 1) + (row ^^^ bit * 5)) % 3 == 0;
        }
        table += [bits];
    }
    table
}

@Test()
operation TestLookupViaPPWidthAndAddressMatrix() : Unit {
    let widths = [0, 1, 2, 4, 8];
    for n in 0..4 {
        let rows = 1 <<< n;
        for width in widths {
            let data = BuildDeterministicTable(rows, width);
            for preferMbu in [true, false] {
                let eqPP = CheckOperationsAreEqual(
                    n + width,
                    qs => LookupViaPPWithUncompute(preferMbu, data, qs[0..n - 1], qs[n...]),
                    qs => Adjoint Std.TableLookup.Select(data, qs[0..n - 1], qs[n...])
                );
                Fact(
                    eqPP,
                    $"LookupViaPPWithUncompute(MBU={preferMbu}) should match Select for n={n}, W={width}."
                );

                let eqSplit = CheckOperationsAreEqual(
                    n + width,
                    qs => LookupViaSplitPPWithUncompute(preferMbu, data, qs[0..n - 1], qs[n...]),
                    qs => Adjoint Std.TableLookup.Select(data, qs[0..n - 1], qs[n...])
                );
                Fact(
                    eqSplit,
                    $"LookupViaSplitPPWithUncompute(MBU={preferMbu}) should match Select for n={n}, W={width}."
                );
            }
        }
    }
}

@Test()
operation TestLookupViaSplitPPAddressZeroAndNormalization() : Unit {
    use emptyAddr = Qubit[0];
    use target3 = Qubit[3];

    // Shorter (empty) data pads with false rows.
    for preferMbu in [true, false] {
        LookupViaSplitPPWithUncompute(preferMbu, [], emptyAddr, target3);
        Fact(CheckAllZero(target3), "Empty data lookup with n=0 should leave target in |0⟩.");

        // Longer data is truncated to 2^0 = 1 row.
        let data = [[true, false, true], [false, true, false]];
        LookupViaSplitPPWithUncompute(preferMbu, data, emptyAddr, target3);
        ApplyPauliFromBitString(PauliX, true, data[0], target3);
        Fact(CheckAllZero(target3), $"n=0 LookupViaSplitPP(MBU={preferMbu}) should apply data[0].");
    }
}

@Config(Unrestricted)
@Test()
operation TestLookupViaSplitPPDense6BitResourceCounts() : Unit {
    let n = 6;
    let width = 15;
    let data = BuildDeterministicTable(1 <<< n, width);
    use addr = Qubit[n];
    use target = Qubit[width];

    // Verify functional correctness over uniform superposition and basis states for both modes.
    for preferMbu in [true, false] {
        ApplyToEach(H, addr);
        LookupViaSplitPPWithUncompute(preferMbu, data, addr, target);
        Adjoint Std.TableLookup.Select(data, addr, target);
        ApplyToEach(H, addr);
        Fact(
            CheckAllZero(addr + target),
            $"LookupViaSplitPP(MBU={preferMbu}) must match Select on n={n}, W={width} superposition."
        );
    }

    // MBU = true: <= 57 AND/CCZ total and <= 9 aux qubits regardless of W = 15.
    StartCountingQubits();
    StartCountingOperation(AND);
    StartCountingOperation(Adjoint AND);
    StartCountingOperation(CCNOT);
    StartCountingOperation(Adjoint CCNOT);
    StartCountingOperation(Std.Measurement.MResetZ);
    StartCountingOperation(Std.Measurement.MResetX);
    LookupViaSplitPPWithUncompute(true, data, addr, target);
    let auxMbu = StopCountingQubits();
    let andMbu = StopCountingOperation(AND);
    let adjAndMbu = StopCountingOperation(Adjoint AND);
    let ccnotMbu = StopCountingOperation(CCNOT);
    let adjCcnotMbu = StopCountingOperation(Adjoint CCNOT);
    let measZMbu = StopCountingOperation(Std.Measurement.MResetZ);
    let measXMbu = StopCountingOperation(Std.Measurement.MResetX);
    ResetAll(target);

    Fact(auxMbu <= 9, $"Expected <= 9 aux qubits for n=6 split PP, got {auxMbu}.");
    Fact(andMbu <= 57, $"Expected <= 57 AND gates for n=6 split PP MBU=true, got {andMbu}.");
    Fact(
        andMbu + ccnotMbu + adjCcnotMbu <= 57,
        $"Expected <= 57 total AND+CCNOT gates for n=6 MBU=true, got {andMbu + ccnotMbu + adjCcnotMbu}."
    );
    Fact(andMbu > 8, $"Expected cross-product AND sharing to trigger on dense n=6 table, got {andMbu}.");
    Fact(adjAndMbu == andMbu, $"Expected Adjoint AND count ({adjAndMbu}) to match AND count ({andMbu}).");
    Fact(measZMbu == andMbu, $"Expected MResetZ count ({measZMbu}) to match AND count ({andMbu}).");
    Fact(measXMbu == 0, $"Expected 0 MResetX calls, got {measXMbu}.");

    // MBU = false: 0 measurements, 0 AND gates, <= 114 total CCNOTs (including Adjoint CCNOT), <= 9 aux qubits.
    StartCountingQubits();
    StartCountingOperation(AND);
    StartCountingOperation(Adjoint AND);
    StartCountingOperation(CCNOT);
    StartCountingOperation(Adjoint CCNOT);
    StartCountingOperation(Std.Measurement.MResetZ);
    StartCountingOperation(Std.Measurement.MResetX);
    LookupViaSplitPPWithUncompute(false, data, addr, target);
    let auxCcx = StopCountingQubits();
    let andCcx = StopCountingOperation(AND);
    let adjAndCcx = StopCountingOperation(Adjoint AND);
    let ccnotCcx = StopCountingOperation(CCNOT);
    let adjCcnotCcx = StopCountingOperation(Adjoint CCNOT);
    let measZCcx = StopCountingOperation(Std.Measurement.MResetZ);
    let measXCcx = StopCountingOperation(Std.Measurement.MResetX);
    ResetAll(target);

    let totalCcnotCcx = ccnotCcx + adjCcnotCcx;
    Fact(auxCcx <= 9, $"Expected <= 9 aux qubits for n=6 split PP MBU=false, got {auxCcx}.");
    Fact(andCcx == 0, $"Expected 0 AND gates for MBU=false, got {andCcx}.");
    Fact(adjAndCcx == 0, $"Expected 0 Adjoint AND gates for MBU=false, got {adjAndCcx}.");
    Fact(measZCcx == 0, $"Expected 0 MResetZ calls for MBU=false, got {measZCcx}.");
    Fact(measXCcx == 0, $"Expected 0 MResetX calls for MBU=false, got {measXCcx}.");
    Fact(totalCcnotCcx <= 114, $"Expected <= 114 CCNOT gates for n=6 MBU=false, got {totalCcnotCcx}.");
    Fact(totalCcnotCcx > 16, $"Expected cross-product CCNOT gates on dense n=6 table, got {totalCcnotCcx}.");
}

@Config(Unrestricted)
@Test()
operation TestLookupViaSplitPPThresholdSharing() : Unit {
    let n = 6;
    use addr = Qubit[n];

    // Table with a single 2-bit cross term (bit 0 AND bit 3 -> index 9) and W = 2:
    // MBU=true (threshold=2) allocates 1 shared ancilla (9 total) and 1 cross AND (9 total).
    // MBU=false (threshold=3) allocates 0 shared ancilla (8 total) and 2 direct CCNOTs (18 total).
    mutable twoBitData : Bool[][] = [];
    for i in 0..(1 <<< n) - 1 {
        let bit = i &&& 9 == 9;
        twoBitData += [[bit, bit]];
    }
    use target2 = Qubit[2];

    StartCountingQubits();
    StartCountingOperation(AND);
    StartCountingOperation(CCNOT);
    StartCountingOperation(Adjoint CCNOT);
    LookupViaSplitPPWithUncompute(true, twoBitData, addr, target2);
    let auxTwoMbu = StopCountingQubits();
    let andTwoMbu = StopCountingOperation(AND);
    let ccnotTwoMbu = StopCountingOperation(CCNOT) + StopCountingOperation(Adjoint CCNOT);
    ResetAll(target2);
    Fact(auxTwoMbu == 9, $"Expected 9 aux qubits for 2-bit cross term with MBU=true, got {auxTwoMbu}.");
    Fact(andTwoMbu == 9, $"Expected 9 AND gates (8 PP + 1 shared cross) with MBU=true, got {andTwoMbu}.");
    Fact(ccnotTwoMbu == 0, $"Expected 0 direct CCNOT gates with MBU=true, got {ccnotTwoMbu}.");

    StartCountingQubits();
    StartCountingOperation(AND);
    StartCountingOperation(CCNOT);
    StartCountingOperation(Adjoint CCNOT);
    StartCountingOperation(Std.Measurement.MResetZ);
    LookupViaSplitPPWithUncompute(false, twoBitData, addr, target2);
    let auxTwoCcx = StopCountingQubits();
    let andTwoCcx = StopCountingOperation(AND);
    let ccnotTwoCcx = StopCountingOperation(CCNOT) + StopCountingOperation(Adjoint CCNOT);
    let measTwoCcx = StopCountingOperation(Std.Measurement.MResetZ);
    ResetAll(target2);
    Fact(auxTwoCcx == 8, $"Expected 8 aux qubits for 2-bit cross term with MBU=false, got {auxTwoCcx}.");
    Fact(andTwoCcx == 0, $"Expected 0 AND gates with MBU=false, got {andTwoCcx}.");
    Fact(measTwoCcx == 0, $"Expected 0 measurements with MBU=false, got {measTwoCcx}.");
    Fact(ccnotTwoCcx == 18, $"Expected 18 CCNOT gates (16 PP + 2 direct cross) with MBU=false, got {ccnotTwoCcx}.");

    // W = 1 never allocates a cross ancilla regardless of MBU mode.
    let singleBitData = BuildDeterministicTable(1 <<< n, 1);
    use target1 = Qubit[1];
    for preferMbu in [true, false] {
        StartCountingQubits();
        LookupViaSplitPPWithUncompute(preferMbu, singleBitData, addr, target1);
        let auxSingle = StopCountingQubits();
        ResetAll(target1);
        Fact(auxSingle == 8, $"Expected 8 aux qubits for W=1 (MBU={preferMbu}), got {auxSingle}.");
    }
}
