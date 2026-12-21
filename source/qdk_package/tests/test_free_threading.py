# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

import subprocess
import sys
import sysconfig
from textwrap import dedent

import pytest


@pytest.mark.skipif(
    sysconfig.get_config_var("Py_GIL_DISABLED") != 1,
    reason="Requires a free-threaded Python build",
)
def test_imports_keep_gil_disabled() -> None:
    code = dedent("""
        import sys

        assert not sys._is_gil_enabled(), "Python started with the GIL enabled"
        import pyqir
        assert not sys._is_gil_enabled(), "Importing pyqir enabled the GIL"
        import qdk
        assert not sys._is_gil_enabled(), "Importing qdk enabled the GIL"
    """)
    # Isolated mode tests installed wheels without inheriting PYTHON_GIL.
    result = subprocess.run(
        [sys.executable, "-I", "-c", code],
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert result.returncode == 0, result.stdout + result.stderr
