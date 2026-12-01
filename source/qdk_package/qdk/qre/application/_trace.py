# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from .._application import Application
from .._qre import Trace


@dataclass
class TraceApplication(Application[None]):
    """Reuse a generated trace without rerunning the original application."""

    trace: Trace

    def get_trace(self, parameters: None = None) -> Trace:
        """Return the original trace for the estimation transforms."""
        return self.trace

    @staticmethod
    def from_file(path: str | Path) -> TraceApplication:
        """Load a serialized trace from a UTF-8 JSON file.

        File access and trace deserialization errors propagate to the caller.
        """
        return TraceApplication(
            Trace.from_json(Path(path).read_text(encoding="utf-8"))
        )
