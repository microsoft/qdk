# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

import math
from collections import Counter
from collections.abc import Iterable, Mapping, Sequence


def statistical_tolerance(shots: int, probability: float, tolerance: float) -> float:
    """Return the larger of *tolerance* and a 5-sigma bound for *shots* trials."""
    sigma = math.sqrt(probability * (1.0 - probability) / shots)
    if sigma == 0.0:
        return tolerance
    return max(tolerance, 5.0 * sigma + 1.0 / shots)


def check_histogram(
    results: Sequence[str] | Counter[str],
    expected_probs: Mapping[str, float],
    tolerance: float = 0.05,
) -> None:
    """Assert that *results* frequencies match *expected_probs* within statistical tolerance."""
    hist = results if isinstance(results, Counter) else Counter(results)
    n = sum(hist.values())
    assert n > 0, "No results to check"
    for key in set(expected_probs) | set(hist):
        actual_prob = hist.get(key, 0) / n
        expected_prob = expected_probs.get(key, 0.0)
        allowed = statistical_tolerance(n, expected_prob, tolerance)
        assert abs(actual_prob - expected_prob) <= allowed, (
            f"Key '{key}': expected ~{expected_prob:.2f}, got {actual_prob:.3f} "
            f"({hist.get(key, 0)}/{n}), tolerance {allowed:.3f}"
        )


def expect_distribution(
    results: Iterable[str],
    expected: Mapping[str, float],
    *,
    tolerance: float = 0.01,
) -> None:
    """Assert that *results* frequencies match *expected* within statistical tolerance."""
    check_histogram(Counter(results), expected, tolerance=tolerance)
