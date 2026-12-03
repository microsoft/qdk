# Copyright (c) Microsoft Corporation.
# Licensed under the MIT License.

# Tests rely on the qdk wheel being installed in the venv (with the compiled
# _native extension).  Do NOT add the source tree to sys.path here – that
# would shadow the installed package with the local source directory, which
# does not contain the compiled extension module.

from importlib.util import find_spec
import os

import pytest

if find_spec("hypothesis") is not None:
    from hypothesis import Verbosity, settings

    settings.register_profile("factory")
    settings.register_profile("build", print_blob=True, deadline=1000)
    settings.register_profile("fast", max_examples=10)
    settings.register_profile("thorough", print_blob=True, max_examples=1000)
    settings.register_profile("debug", max_examples=10, verbosity=Verbosity.verbose)
    settings.register_profile("no_deadline", deadline=None)
    settings.load_profile(os.getenv("HYPOTHESIS_PROFILE", "fast"))


@pytest.fixture(scope="session")
def context():
    """Shared qdk.Context object to be reused accross tests."""
    # Imported here so pure-Python tests can run without the native build.
    from qdk import Context

    return Context()
