"""Exercise the real polling loop at simulated deadline ticks with inert power commands."""
from pathlib import Path
import subprocess
import unittest

TEMPLATE = Path(__file__).resolve().parents[2] / 'docker/worker/templates/discover.sh.j2'


class DiscoveryWait(unittest.TestCase):
    def run_loop(self, remaining, deadline, action):
        source = TEMPLATE.read_text()
        init = source.split('POLL_INTERVAL=5\n', 1)[1].split('# Flag', 1)[0]
        loop = source[source.index('FRESH_POLL=0\nACTION=""'):]
        # All system effects are stubs. Jump over idle ticks, preserving the final poll.
        stubs = """
discovery_uptime() { printf '%s' "$ATTEMPTS"; }
WAIT_STARTED=0
media_timeout() { shift; "$@"; }
render_status() { :; }
ping_phase() { printf '%s %s\\n' "$1" "$ATTEMPTS"; }
poweroff() { :; }
reboot() { :; }
halt() { :; }
wget() {
    if [ "$ATTEMPTS" = 0 ]; then
        printf '{"action":"wait","remaining_seconds":%s}' "$FIRST"
    elif [ "$ATTEMPTS" = "$END" ] && [ -n "$FINAL" ]; then
        printf '{"action":"%s","remaining_seconds":0}' "$FINAL"
    fi
}
sleep() {
    if [ "$1" = 1 ] && [ "$ATTEMPTS" = 0 ]; then
        test "$MAX_ATTEMPTS" = "$END" || exit 9
        ATTEMPTS=$((END - 1))
    fi
}
"""
        return subprocess.run(['/bin/sh'], input='POLL_INTERVAL=5\n'+init+stubs+loop,
                              env={'PATH':'/usr/bin:/bin','FIRST':remaining,'END':str(deadline),'FINAL':action},
                              text=True, capture_output=True, check=True, timeout=5).stdout

    def test_deadlines(self):
        for duration in (3600, 43200, 86400):
            with self.subTest(duration=duration):
                self.assertIn(f'action_timeout_poweroff {duration}', self.run_loop(str(duration),duration,''))
                output = self.run_loop(str(duration),duration,'reboot')
                self.assertIn(f'action_reboot {duration}',output)
                self.assertNotIn('action_timeout_poweroff',output)
        for unsupported in ('99999999999999', '86401', '1.5', '1e2', '12x', '-1', '"1"', '01', ''):
            self.assertIn('action_timeout_poweroff 3600',self.run_loop(unsupported,3600,''))


if __name__ == '__main__':
    unittest.main()
