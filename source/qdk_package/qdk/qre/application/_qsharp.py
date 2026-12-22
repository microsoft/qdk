# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.


from __future__ import annotations

import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Sequence

from ... import telemetry_events
from ..._interpreter import _get_context_or_default
from ...estimator import LogicalCounts
from .. import property_keys
from .._application import Application
from .._qre import Trace
from .._trace import PSSPC
from ..interop import trace_from_entry_expr_cached
from ..interop._qsharp import _native_trace_args


@dataclass
class QSharpApplication(Application[None]):
    """Application that produces a resource estimation trace from Q# code.

    Accepts a Q# entry expression string, a callable, or pre-computed
    ``LogicalCounts``.

    Attributes:
        entry_expr (str | Callable | LogicalCounts): The Q# entry
            expression, a callable returning logical counts, or
            pre-computed logical counts.
        args (tuple): The arguments to pass to the callable, if one is
            provided. Default is an empty tuple.
        cache_dir (Path): Directory for caching compiled traces.
        use_cache (bool): Whether to use the trace cache. Default is False.
        use_trace_backend (bool): Whether to build traces directly from a Q# backend
            instead of via logical counts. Default is False.
    """

    entry_expr: str | Callable | LogicalCounts
    args: tuple = ()
    cache_dir: Path = field(
        default=Path.home() / ".cache" / "re3" / "qsharp", repr=False
    )
    use_cache: bool = field(default=False, repr=False)
    use_trace_backend: bool = field(default=False, repr=False)

    def __post_init__(self):
        """Log telemetry for QSharpApplication creation."""
        telemetry_events.on_qre_application_created("QSharpApplication")

    def stream_psspc(
        self, *, compute_capacity: int, policies: Sequence[PSSPC]
    ) -> list[Trace]:
        """EXPERIMENTAL: Run Q# once and return LRU-placed PSSPC layouts in policy order.

        This API may change or be removed in a future release.

        ``compute_capacity`` is a positive absolute number of compute qubits.
        The native backend processes gates in chunks without retaining the full
        gate trace. All policies share the same measurements and placement.
        This method bypasses the file cache and logical counter, regardless of
        ``use_cache`` and ``use_trace_backend``. It does not change ``get_trace``.

        Each layout's ``EVALUATION_TIME`` records the elapsed time for the
        shared native call, including placement and PSSPC synthesis. Do not sum it
        across layouts or compare it directly with ``get_trace()`` timing.

        Use explicit iterations instead of ``RepeatEstimates`` and omit manual
        memory transfers. Logical counts cannot be streamed. The results are
        already synthesized; do not apply placement or PSSPC again.

        Example:
            ``app.stream_psspc(compute_capacity=32, policies=[PSSPC()])``
        """
        if isinstance(self.entry_expr, LogicalCounts):
            raise TypeError("Streaming requires a Q# expression or callable")
        if isinstance(compute_capacity, bool) or not isinstance(compute_capacity, int):
            raise TypeError("compute_capacity must be an integer")
        if compute_capacity <= 0:
            raise ValueError("compute_capacity must be positive")
        if not policies:
            raise ValueError("At least one PSSPC policy is required")
        if not all(isinstance(policy, PSSPC) for policy in policies):
            raise TypeError("Expected PSSPC policies")
        context = _get_context_or_default(self.entry_expr)
        start = time.time_ns()
        layouts, width = context._interpreter.stream_psspc(
            compute_capacity,
            [policy._psspc for policy in policies],
            *_native_trace_args(self.entry_expr, self.args),
        )
        elapsed = time.time_ns() - start
        for layout in layouts:
            layout.set_property(property_keys.EVALUATION_TIME, elapsed)
            layout.set_property(property_keys.ALGORITHM_COMPUTE_QUBITS, width)
            layout.set_property(property_keys.ALGORITHM_MEMORY_QUBITS, 0)
        return layouts

    def get_trace(self, parameters: None = None) -> Trace:
        """Return the resource estimation trace for the Q# program.

        Args:
            parameters (None): Unused. Defaults to None.

        Returns:
            Trace: The resource estimation trace.
        """
        if self.use_cache and isinstance(self.entry_expr, str):
            cache_path = self.cache_dir / f"{self.entry_expr}.json"
        else:
            cache_path = None

        return trace_from_entry_expr_cached(
            self.entry_expr,
            cache_path=None if self.use_trace_backend else cache_path,
            use_trace_backend=self.use_trace_backend,
            args=self.args,
        )
