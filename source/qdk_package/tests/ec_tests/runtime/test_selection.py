import pytest


@pytest.mark.parametrize(
    "patterns, flags, expected",
    [
        ([], (None, None), True),
        ([{"first": 0}], (False, None), True),
        ([{"first": 0}], (True, False), False),
        ([{"first": 0}], (None, False), None),
        ([{"first": 0, "second": 0}], (None, True), False),
        ([{"first": 0}, {"second": 1}], (None, True), True),
        ([{"flags[0]": 0, "second": 1}], (False, True), True),
        ([{}], (None, None), True),
    ],
)
def test_selection_is_decisive_three_valued_or_of_and(patterns, flags, expected):
    from qdk.simulation._qodec.selection import prepare_selection

    select = prepare_selection(("first", "second"), patterns)
    assert select.accepts(flags) is expected


@pytest.mark.parametrize(
    "patterns", [[{"missing": 0}], [{"flags[2]": 0}], [{"reject": 0, "flags[0]": 1}]]
)
def test_selection_rejects_invalid_flag_references(patterns):
    from qdk.simulation._qodec.selection import prepare_selection

    with pytest.raises(ValueError, match="flag"):
        prepare_selection(("reject",), patterns)
