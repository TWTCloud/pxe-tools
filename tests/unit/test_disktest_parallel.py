"""Run the end of the real disk test script with two tests at once and inert disks."""
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import unittest

from jinja2 import Environment, StrictUndefined

TEMPLATE = Path(__file__).resolve().parents[2] / 'docker/worker/templates/disktest.sh.j2'


def served_script():
    # Jinja reads `${#name}` as the start of a comment: only the rendered script tells.
    return Environment(undefined=StrictUndefined).from_string(TEMPLATE.read_text()).render(pxe_ip='192.0.2.1')


class DiskTestParallel(unittest.TestCase):
    def run_job(self, verdicts):
        source = served_script()
        run_one_test = source[source.index('run_one_test() {'):source.index('# ---- Banner TTY')]
        # The fake disks are plain files.
        run_one_test = run_one_test.replace('[ ! -b "$onedev" ]', '[ ! -e "$onedev" ]')
        ending = source[source.index('# END disktest-banner'):]
        # All system effects are stubs. A test only ends once the other one has started.
        stubs = r"""
TEST_ID=7; MAC=02:00:00:00:00:2a; BOOT_TOKEN=x; API_BASE=http://192.0.2.1/api; POST_ACTION=wait; DT_IN_SESSION=1
PARALLEL=true; JOB_COUNT=2; JOBS_FILE="$WORK_DIR/jobs"
render_dt_banner() { :; }
capture_smart() { :; }
post_result() { echo "result $1 $3" >> "$WORK_DIR/log"; }
log_line() { :; }
verify_job_targets() { cp "$1" "$2"; }
sleep() { command sleep 0.05; }
reboot() { :; }
poweroff() { echo poweroff >> "$WORK_DIR/log"; }
halt() { :; }
wget() { for url; do :; done; echo "${url##*/}" >> "$WORK_DIR/log"; }
run_badblocks() {
    : > "$WORK_DIR/started-$1"
    while [ ! -e "$WORK_DIR/started-sda" ] || [ ! -e "$WORK_DIR/started-sdb" ]; do sleep 1; done
    echo "$(cat "$3")|0|1"
}
"""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for disk, verdict in verdicts.items():
                (root / f'disk-{disk}').write_text(verdict)
            (root / 'jobs').write_text(''.join(f'{disk}|badblocks_fixed_rw|{root}/disk-{disk}\n' for disk in verdicts))
            (root / 'script').write_text(stubs + run_one_test + ending)
            with (root / 'output').open('w') as output:
                process = subprocess.Popen(['/bin/sh', str(root / 'script')],
                                           env={'PATH': '/usr/bin:/bin', 'WORK_DIR': directory},
                                           stdout=output, stderr=output, start_new_session=True)
                try:
                    status = process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    self.fail('both tests are over but the job never ends: ' + (root / 'log').read_text())
                finally:
                    try:
                        os.killpg(process.pid, signal.SIGKILL)
                    except (ProcessLookupError, PermissionError):
                        pass  # Everything already ended.
                    process.wait()
            self.assertEqual(status, 0, (root / 'output').read_text())
            return (root / 'log').read_text().splitlines()

    def test_two_tests_at_once_end_and_report_a_failure(self):
        for second, overall in (('passed', 'success'), ('failed', 'failed')):
            with self.subTest(second=second):
                log = self.run_job({'sda': 'passed', 'sdb': second})
                self.assertEqual(sorted(log[:2]), ['result sda passed', f'result sdb {second}'])
                self.assertEqual(log[2:], [f'disktest-end?test_id=7&mac=02:00:00:00:00:2a&status={overall}'])


class DiskTestScreen(unittest.TestCase):
    """The progress shown on the machine itself, on terminal 4."""
    STATES = {
        'nvme0n1': ('/dev/nvme0n1', 'serial', 'S3Z9NB0K123456', 'badblocks_fixed_rw|verify1|100|12345|599940|'),
        'sda': ('/dev/sda', 'wwid', 'naa.600224801234567890abcdef12345678', 'badblocks_long_rw|write2|7|0|36000|'),
        'sdb': ('-', 'serial', 'REFUSED-1', 'badblocks_quick_ro|done|100|0|0|failed'),
        'vda': ('/dev/vda', 'single', '32212254720', 'badblocks_quick_ro|done|100|0|0|passed'),
    }

    def screen(self, disks, cols, rows):
        source = served_script()
        block = source[source.index('B_COLS=0; B_ROWS=0'):source.index('# END disktest-banner')]
        block = block.replace('/dev/tty4', '/dev/stdout').replace('> /dev/stdout 2>/dev/null', '')
        with tempfile.TemporaryDirectory() as directory:
            for disk in disks:
                for name, value in zip(('dev', 'kind', 'serial', 'state'), self.STATES[disk]):
                    (Path(directory) / f'{name}-{disk}').write_text(value + '\n')
            script = f'stty() {{ echo {rows} {cols}; }}\n{block}\nrender_dt_banner\n'
            return subprocess.run(['/bin/sh'], input=script, encoding='utf-8', capture_output=True, check=True,
                                  timeout=10, env={'PATH': '/usr/bin:/bin', 'WORK_DIR': directory, 'CHVT': '',
                                                   'TRACK_URL': 'http://192.0.2.1/tasks/12'}).stdout

    def lines(self, *arguments):
        return re.sub(r'\x1b(c|\[[0-9;?]*[A-Za-z])', '', self.screen(*arguments)).splitlines()

    def test_progress_fits_a_small_console(self):
        for disk, (device, _, serial, _) in self.STATES.items():
            with self.subTest(disk=disk):
                lines = self.lines([disk], 80, 25)
                self.assertLessEqual(max(map(len, lines)), 79, '\n'.join(lines))
                self.assertLessEqual(len(lines), 24)
                shown = '\n'.join(lines)
                expected = ('REFUSE',) if device == '-' else (device, serial)
                for text in ('TESTS DE DISQUE EN COURS', 'http://192.0.2.1/tasks/12', *expected):
                    self.assertIn(text, shown)

    def test_progress_stays_centred_and_whole_on_every_console(self):
        for cols, rows in ((80, 25), (100, 37), (170, 48)):
            with self.subTest(cols=cols, rows=rows):
                lines = self.lines(list(self.STATES), cols, rows)
                self.assertLess(max(map(len, lines)), cols, '\n'.join(lines))
                rules = [line for line in lines if '=====' in line]
                self.assertEqual(len(rules), 3)
                for rule in rules:
                    left, right = len(rule) - len(rule.lstrip()), cols - len(rule)
                    self.assertLessEqual(abs(left - right), 2, rule)

    def test_a_redraw_erases_the_end_of_longer_lines(self):
        lines = [line for line in self.screen(['sda'], 80, 25).splitlines() if '/dev/sda' in line]
        self.assertTrue(lines and all(line.endswith('\x1b[K') for line in lines), lines)


if __name__ == '__main__':
    unittest.main()
