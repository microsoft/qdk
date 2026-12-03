# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

# Tests rely on the qdk wheel being installed in the venv (with the compiled
# _native extension).  Do NOT add the source tree to sys.path here – that
# would shadow the installed package with the local source directory, which
# does not contain the compiled extension module.

import pytest


@pytest.fixture(scope="session")
def context():
    """Shared qdk.Context object to be reused accross tests."""
    # Imported here so pure-Python tests can run without the native build.
    from qdk import Context

    return Context()
