# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

from unittest.mock import Mock, call, patch

import pytest
from IPython.core.formatters import DisplayFormatter

from qsharp_widgets import Circuit

WIDGET_MIME = "application/vnd.jupyter.widget-view+json"


@pytest.fixture
def widget() -> Circuit:
    circuit = Mock()
    circuit.json.return_value = '{"circuits":[]}'
    return Circuit(circuit)


@patch("IPython.display.DisplayHandle")
def test_svg_changes_update_the_same_output(handle: Mock, widget: Circuit) -> None:
    assert DisplayFormatter().format(widget) == ({}, {})
    display = handle.return_value
    initial = display.display.call_args.args[0]
    assert initial[WIDGET_MIME]["model_id"] == widget.model_id
    assert "text/plain" in initial
    assert "image/svg+xml" not in initial

    collapsed = '<svg xmlns="http://www.w3.org/2000/svg"><rect/></svg>'
    expanded = '<svg xmlns="http://www.w3.org/2000/svg"><circle/></svg>'
    for svg in (collapsed, expanded, expanded, collapsed):
        widget._svg = svg

    display.display.assert_called_once()
    assert display.update.call_args_list == [
        call({**initial, "image/svg+xml": svg}, **display.display.call_args.kwargs)
        for svg in (collapsed, expanded, collapsed)
    ]


@patch("IPython.display.DisplayHandle")
def test_repeated_displays_are_independent(handle: Mock, widget: Circuit) -> None:
    first, second = Mock(), Mock()
    handle.side_effect = [first, second]
    formatter = DisplayFormatter()
    formatter.format(widget)
    formatter.format(widget)
    assert (
        first.display.call_args.args[0][WIDGET_MIME]["model_id"]
        != second.display.call_args.args[0][WIDGET_MIME]["model_id"]
    )
    widget._svg = '<svg xmlns="http://www.w3.org/2000/svg"/>'
    first.update.assert_called_once()
    second.update.assert_not_called()
