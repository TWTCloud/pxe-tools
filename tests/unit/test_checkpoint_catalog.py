#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Every checkpoint the worker sends for an installation is one the console records."""
import ast
import json
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
# Position of the checkpoint code among each sender's arguments.
SENDERS = {'send_checkpoint': 2, 'send_install_checkpoint': 1}


def sent_codes(source):
    tree = ast.parse(source)
    constants = {target.id: node.value.value for node in tree.body
                 if isinstance(node, ast.Assign) and isinstance(node.value, ast.Constant)
                 for target in node.targets if isinstance(target, ast.Name)}
    codes = set()
    for function in tree.body:
        # The senders forward the code they were given.
        if not isinstance(function, ast.FunctionDef) or function.name in SENDERS:
            continue
        for call in ast.walk(function):
            if isinstance(call, ast.Call) and getattr(call.func, 'id', None) in SENDERS:
                code = call.args[SENDERS[call.func.id]]
                if isinstance(code, ast.Constant):
                    codes.add(code.value)
                elif isinstance(code, ast.Name) and code.id in constants:
                    codes.add(constants[code.id])
                else:
                    raise AssertionError(f'{function.name} line {call.lineno}: checkpoint code is not a constant')
    return codes


class WorkerCheckpointCatalog(unittest.TestCase):
    def test_the_console_records_every_installation_checkpoint_of_the_worker(self):
        catalog = json.loads((ROOT / 'server/src/checkpoints.json').read_text(encoding='utf-8'))
        sent = sent_codes((ROOT / 'app/worker.py').read_text(encoding='utf-8'))
        self.assertIn('os_first_boot_assumed', sent)
        for kind in ('install_only', 'reinstall'):
            recorded = {step[key] for step in catalog[kind] for key in ('code', 'assumed') if key in step}
            with self.subTest(kind=kind):
                self.assertEqual(sent - recorded, set())


if __name__ == '__main__':
    unittest.main()
