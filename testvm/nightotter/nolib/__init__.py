"""NightOtter, BackOtter's nightly test rotation (testvm/nightotter/README.md)."""

import os
import sys

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))    # testvm/nightotter
CHECKOUT = os.path.dirname(os.path.dirname(HERE))
TEST2 = os.path.join(CHECKOUT, "testvm", "test2")
if TEST2 not in sys.path:
    sys.path.insert(0, TEST2)

DAY = 86400
CYCLE_DAYS = 7


class Refused(Exception):
    """The night can't be planned or run, and why: it is never guessed around."""
