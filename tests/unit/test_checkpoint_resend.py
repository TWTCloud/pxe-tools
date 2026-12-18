#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""A playbook checkpoint whose confirmation is lost is sent once more, under the same key."""
import http.server
from pathlib import Path
import sys
import threading
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'app'))
import worker

LOST = None  # The console closes the connection without replying.
JOB = {'install_id': 3, 'action_id': 7, 'action_token': 'a' * 64, 'mac': '02:00:00:00:00:01'}


class Console(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get('Content-Length', 0)))
        self.server.received.append((self.headers.get('X-PXE-Checkpoint-Id'), self.path, body))
        reply = self.server.replies.pop(0)
        if reply is LOST:
            self.close_connection = True
            return
        self.send_response(200)
        self.send_header('Content-Length', str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)

    def log_message(self, *_):
        pass


class CheckpointResend(unittest.TestCase):
    def console(self, *replies):
        server = http.server.HTTPServer(('127.0.0.1', 0), Console)
        server.replies, server.received = list(replies), []
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        url = f'http://127.0.0.1:{server.server_port}/api/internal/checkpoint'
        for patcher in (patch.object(worker, 'CHECKPOINT_API_URL', url),
                        patch.object(worker, 'CHECKPOINT_RETRY_DELAY_S', 0)):
            patcher.start()
            self.addCleanup(patcher.stop)
        return server.received

    def send(self):
        with patch.object(worker, 'append_install_log') as log:
            worker.send_install_checkpoint(JOB, 'ansible_finished', {'returncode': 0})
        return log

    def test_a_lost_reply_is_resent_once_under_the_same_key(self):
        received = self.console(LOST, b'accepted\n')
        self.send().assert_not_called()
        self.assertEqual(len(received), 2)
        self.assertEqual(received[0], received[1])
        key = received[0][0]
        self.assertRegex(key, r'\A[0-9a-f]{32}\Z')
        self.assertIn('code=ansible_finished', received[0][1])

    def test_an_unconfirmed_write_is_resent(self):
        received = self.console(b'', b'accepted\n')
        self.send().assert_not_called()
        self.assertEqual(len(received), 2)

    def test_a_confirmed_checkpoint_is_sent_once(self):
        received = self.console(b'accepted\n')
        self.send().assert_not_called()
        self.assertEqual(len(received), 1)

    def test_a_definitive_loss_is_written_to_the_installation_log(self):
        received = self.console(LOST, LOST)
        log = self.send()
        self.assertEqual(len(received), 2)
        log.assert_called_once()
        install_id, message = log.call_args.args
        self.assertEqual(install_id, 3)
        self.assertIn('pas enregistré le jalon ansible_finished', message)

    def test_a_closed_action_is_final(self):
        received = self.console(b'closed\n')
        self.send().assert_called_once()
        self.assertEqual(len(received), 1)

    def test_other_checkpoints_keep_a_single_unkeyed_send(self):
        received = self.console(b'')
        self.assertTrue(worker.send_checkpoint(JOB['action_token'], JOB['mac'], 'os_first_boot_assumed'))
        self.assertEqual([request[0] for request in received], [None])


if __name__ == '__main__':
    unittest.main()
