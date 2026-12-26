"""Run the end of the real disk test script with two tests at once and inert disks."""
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import unittest

TEMPLATE = Path(__file__).resolve().parents[2] / 'docker/worker/templates/disktest.sh.j2'


class DiskTestParallel(unittest.TestCase):
    def run_job(self, verdicts):
        source = TEMPLATE.read_text()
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


if __name__ == '__main__':
    unittest.main()
