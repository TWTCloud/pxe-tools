"""Exercise the real polling loop at simulated deadline ticks with inert power commands."""
from pathlib import Path
import re
import subprocess
import tempfile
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


class DiscoveryIdentify(unittest.TestCase):
    """The device number on screen, and the banner asked from the console."""

    def test_poll_learns_number_and_banner(self):
        source = TEMPLATE.read_text()
        loop = source[source.index('FRESH_POLL=0\nACTION=""'):]
        stubs = """
discovery_uptime() { printf '%s' "$ATTEMPTS"; }
ATTEMPTS=0; WAIT_STARTED=0; MAX_ATTEMPTS=3600; WINDOW_RECEIVED=0; TICKS_SINCE_POLL=5
RENDERED_ONCE=0; VT_SWITCHED=1; DEVICE_ID=""; IDENTIFY=""
media_timeout() { shift; "$@"; }
render_status() {
    if [ "$FRESH_POLL" = 1 ]; then
        echo "$ATTEMPTS device=$DEVICE_ID identify=$IDENTIFY redraw=$((1 - RENDERED_ONCE)) switch=$((1 - VT_SWITCHED))"
    fi
    RENDERED_ONCE=1; VT_SWITCHED=1
}
ping_phase() { :; }
poweroff() { :; }
reboot() { :; }
halt() { :; }
sleep() { :; }
wget() {
    case "$ATTEMPTS" in
        0) printf '{"action":"wait","remaining_seconds":3600}' ;;
        5) printf '{"action":"wait","device":42,"remaining_seconds":3595}' ;;
        10) printf '{"action":"wait","device":42,"identify":7,"remaining_seconds":3590}' ;;
        15) printf '{"action":"wait","device":42,"identify":8,"remaining_seconds":3585}' ;;
        20) : ;;
        *) printf '{"action":"reboot","remaining_seconds":0}' ;;
    esac
}
"""
        output = subprocess.run(['/bin/sh'], input='POLL_INTERVAL=5\n'+stubs+loop, env={'PATH':'/usr/bin:/bin'},
                                text=True, capture_output=True, check=True, timeout=30).stdout
        self.assertEqual(output.splitlines()[:5], [
            '0 device= identify= redraw=1 switch=0',
            '5 device=42 identify= redraw=1 switch=0',
            '10 device=42 identify=7 redraw=1 switch=1',
            # A second request brings the screen back, even while the banner still runs.
            '15 device=42 identify=8 redraw=1 switch=1',
            # An unreachable server ends the banner but the number stays true.
            '20 device=42 identify= redraw=1 switch=0',
        ])

    def screen(self, device, identify, strip=True, cols=80, rows=25, posted=1):
        source = TEMPLATE.read_text()
        start = source.index('# Banner sur l')
        functions = source[source.index('PADX=$((', start)
                           :source.index('\nif [ "$posted" -eq 1 ]; then\n    echo "Inventaire', start)]
        setup = f"""
posted={posted}; MAC=02:00:00:00:00:2a; IP_ADDR=192.0.2.42; CONSOLE_URL=http://192.0.2.1/admin/inventaire
REMAINING=600; RENDERED_ONCE=0; VT_SWITCHED=0; CHVT=""; B_COLS={cols}; B_ROWS={rows}
DEVICE_ID="{device}"; IDENTIFY="{identify}"
"""
        script = (setup + functions + '\nrender_status\n').replace('/dev/tty4', '/dev/stdout').replace(
            '> /dev/stdout 2>/dev/null', '')
        output = subprocess.run(['/bin/sh'], input=script, env={'PATH':'/usr/bin:/bin'},
                                text=True, capture_output=True, check=True, timeout=10).stdout
        self.assertTrue(output.isascii())
        if strip:
            output = re.sub(r'\x1b(c|\[[0-9;?]*[A-Za-z])', '', output)
        return output.splitlines()

    def test_waiting_screen_fits_a_small_console(self):
        """80x25: nothing wraps, and nothing scrolls away (the cursor needs the 25th line)."""
        for device in ('42', '123456', ''):
            for posted, title in ((1, 'INVENTAIRE TERMINE'), (0, 'NON CONFIRME')):
                with self.subTest(device=device, posted=posted):
                    lines = self.screen(device, '', posted=posted)
                    self.assertLessEqual(len(lines), 24)
                    self.assertLessEqual(max(map(len, lines)), 79)
                    shown = '\n'.join(lines)
                    for expected in ('TWT Deploy', title, '02:00:00:00:00:2a', '192.0.2.42',
                                     'http://192.0.2.1/admin/inventaire', 'Arret automatique', 'Ctrl+Alt+F1'):
                        self.assertIn(expected, shown)
                    self.assertNotIn('CETTE MACHINE', shown)
                    self.assertEqual(re.findall(r'Appareil (\d+)', shown), [device] if device else [])
                    self.assertEqual('##' in shown, bool(device))

    def test_waiting_screen_stays_centred_on_large_consoles(self):
        for cols, rows in ((80, 25), (100, 37), (170, 48)):
            with self.subTest(cols=cols, rows=rows):
                lines = self.screen('42', '', cols=cols, rows=rows)
                self.assertLess(len(lines), rows)
                for block in ('+----', '====='):
                    line = next(line for line in lines if block in line)
                    left, right = len(line) - len(line.lstrip()), cols - len(line)
                    self.assertLessEqual(abs(left - right), 2, line)

    def test_waiting_screen_fits_800x600_and_erases_what_it_overwrites(self):
        raw = self.screen('42', '', strip=False, cols=100, rows=37)
        lines = [line for line in raw if 'Appareil' in line or 'MAC' in line or 'Arret' in line]
        # A redraw over a scrolled screen must not leave the end of the previous lines behind.
        self.assertTrue(lines and all(line.endswith('\x1b[K') for line in lines), lines)
        self.assertLessEqual(len(self.screen('42', '', cols=100, rows=37)), 36)

    def test_banner_fits_a_small_console(self):
        lines = self.screen('42', '7')
        self.assertLessEqual(len(lines), 24)
        self.assertLessEqual(max(map(len, lines)), 79)
        shown = '\n'.join(lines)
        for expected in ('CETTE MACHINE', 'Appareil 42', '02:00:00:00:00:2a', '192.0.2.42', '##  ##   ######'):
            self.assertIn(expected, shown)
        self.assertNotIn('Arret automatique', shown)


class TerminalSwitch(unittest.TestCase):
    """The banner is only seen if a chvt made for this machine brings terminal 4 forward."""
    FOREIGN = b'\x7fELF\x02\x01\x01' + bytes(57)
    LOGGER = b'#!/bin/sh\n[ "$1" = --help ] || echo "%s $1" >> "$CHVT_LOG"\n'

    def switch(self, name, native, served):
        source = (TEMPLATE.parent / name).read_text()
        block = source[source.index('/proc/sys/kernel/printk'):]
        block = block[block.index('\n') + 1:]
        if name == 'discover.sh.j2':
            block = block[:block.index('\nif [ "$posted" -eq 1 ]; then\n    echo "Inventaire')] + '\nrender_status\n'
        else:
            block = block[:block.index('# END disktest-banner')] + '\nrender_dt_banner\n'
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'bin').mkdir()
            (root / 'served').write_bytes(served)
            if native:
                (root / 'bin/chvt').write_bytes(self.LOGGER.replace(b'%s', b'native'))
                (root / 'bin/chvt').chmod(0o755)
            setup = f"""
WORK_DIR={root}; STATIC_BIN_BASE=http://192.0.2.1/static-bin; TRACK_URL=x; FB0_SIZE=
posted=1; MAC=x; IP_ADDR=x; CONSOLE_URL=x; REMAINING=600; RENDERED_ONCE=0; VT_SWITCHED=0; DEVICE_ID=; IDENTIFY=
ping_phase() {{ :; }}
stty() {{ echo 25 80; }}
wget() {{ echo download >> "$CHVT_LOG"; cp {root}/served "$3"; }}
"""
            script = (setup + block).replace('/dev/tty4', '/dev/null').replace('/tmp/chvt', f'{root}/chvt')
            log = root / 'log'
            log.touch()
            subprocess.run(['/bin/sh'], input=script, env={'PATH': f'{root}/bin:/usr/bin:/bin', 'CHVT_LOG': str(log)},
                           cwd=root, text=True, capture_output=True, timeout=10)
            return log.read_text().splitlines()

    def test_uses_a_chvt_that_runs_here(self):
        served = self.LOGGER.replace(b'%s', b'served')
        for name in ('discover.sh.j2', 'disktest.sh.j2'):
            with self.subTest(name):
                # Alpine brings its own, whatever the architecture: the amd64 file is not even fetched.
                self.assertEqual(self.switch(name, True, self.FOREIGN), ['native 4'])
                # The Debian installer has none: the served one is used where it runs.
                self.assertEqual(self.switch(name, False, served), ['download', 'served 4'])
                self.assertEqual(self.switch(name, False, self.FOREIGN), ['download'])


if __name__ == '__main__':
    unittest.main()
