# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

import unittest
from unittest.mock import Mock

from qsharp_widgets import Circuit


class CircuitTests(unittest.TestCase):
    def setUp(self):
        self.circuit = Mock()
        self.circuit.json.return_value = '{"circuits":[]}'

    def test_display_svg_requires_capture_and_render(self):
        with self.assertRaisesRegex(RuntimeError, "capture_svg=True"):
            Circuit(self.circuit).display_svg()
        with self.assertRaisesRegex(RuntimeError, "wait for it to render"):
            Circuit(self.circuit, capture_svg=True).display_svg()

    def test_display_svg_returns_a_snapshot_not_a_live_widget(self):
        widget = Circuit(self.circuit, capture_svg=True)
        widget._svg = '<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0"/></svg>'
        snapshot = widget.display_svg()
        widget._svg = '<svg xmlns="http://www.w3.org/2000/svg"/>'
        self.assertIn('d="M0 0"', snapshot._repr_svg_())
