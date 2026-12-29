"""The mark of widgets only the user's own gesture may use (R5.12).

A widget with this dynamic property, and everything inside it, takes no input from the control
channel (:func:`cfa4_qt.control.refuse_human_only`).
"""

HUMAN_ONLY = "cfa4_human_only"
