# SPDX-License-Identifier: LGPL-3.0-only
"""Tell the worker whether a playbook acted on the machine it provisions.

ansible-playbook exits 0 when its plays match no host, or when the target
only ran controller-side tasks. The worker refuses such a run as a success.
"""
import json
import os

from ansible.plugins.callback import CallbackBase

# These actions run on the controller, or only probe the target: their
# success does not show that the playbook did anything on the machine.
NO_TARGET_EFFECT = frozenset({
    "add_host", "assert", "debug", "fail", "gather_facts", "group_by",
    "import_role", "import_tasks", "include_role", "include_tasks", "include_vars",
    "meta", "pause", "ping", "set_fact", "set_stats", "setup",
    "validate_argument_spec", "wait_for_connection", "win_ping",
})


class CallbackModule(CallbackBase):
    CALLBACK_VERSION = 2.0
    CALLBACK_TYPE = "notification"
    CALLBACK_NAME = "pxe_provision_receipt"
    # Loaded from its path alone, so the operator's callbacks_enabled stays intact.
    CALLBACK_NEEDS_ENABLED = False

    def __init__(self):
        super().__init__()
        self._target = os.environ.get("PXE_PROVISION_TARGET", "")
        self._receipt = os.environ.get("PXE_PROVISION_RECEIPT_FD", "")
        self._effective_tasks = 0

    def v2_runner_on_ok(self, result):
        # ansible-core 2.23 drops the private names that older releases only offer.
        host = getattr(result, "host", None) or result._host
        task = getattr(result, "task", None) or result._task
        if (host.get_name() == self._target and task.delegate_to in (None, "", self._target)
                and task.action.rsplit(".", 1)[-1] not in NO_TARGET_EFFECT):
            self._effective_tasks += 1

    def v2_playbook_on_stats(self, stats):
        if not self._receipt.isdigit():
            return
        receipt = {"target_reached": self._target in stats.processed,
                   "effective_tasks": self._effective_tasks}
        os.write(int(self._receipt), json.dumps(receipt).encode("ascii"))
