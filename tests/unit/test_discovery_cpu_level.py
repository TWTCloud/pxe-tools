#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""The inventory reports the x86-64 level that EL9 and EL10 require."""
from pathlib import Path
import subprocess
import tempfile
import unittest

TEMPLATE = Path(__file__).resolve().parents[2] / 'docker/worker/templates/discover.sh.j2'
V1 = 'fpu sse sse2 lm'
V2 = V1 + ' cx16 lahf_lm pni popcnt sse4_1 sse4_2 ssse3'
V3 = V2 + ' abm avx avx2 bmi1 bmi2 f16c fma movbe xsave'


class CpuLevel(unittest.TestCase):
    def level(self, cpuinfo, arch='x86_64'):
        source = TEMPLATE.read_text()
        start = source.index('CPU_LEVEL="null"')
        script = source[start:source.index('# TPM', start)]
        with tempfile.NamedTemporaryFile('w', suffix='-cpuinfo') as fixture:
            fixture.write(cpuinfo)
            fixture.flush()
            self.assertIn('/proc/cpuinfo', script)
            script = script.replace('/proc/cpuinfo', fixture.name)
            return subprocess.run(['/bin/sh'], input=f'CPU_ARCH={arch}\n{script}\nprintf %s "$CPU_LEVEL"',
                                  text=True, capture_output=True, check=True, timeout=5).stdout

    def test_levels(self):
        for flags, expected in ((V1, '1'), (V2, '2'), (V2 + ' avx avx2', '2'), (V3, '3')):
            with self.subTest(flags=flags):
                processor = f'processor\t: 0\nflags\t\t: {flags}\nbugs\t\t:\n\n'
                self.assertEqual(self.level(processor * 2), expected)

    def test_unreadable_flags_and_other_architectures_stay_unknown(self):
        self.assertEqual(self.level('processor\t: 0\n'), 'null')
        self.assertEqual(self.level('processor\t: 0\nFeatures\t: fp asimd\n', 'aarch64'), 'null')

    def test_the_level_is_sent_with_the_inventory(self):
        self.assertIn('"cpu_level": $CPU_LEVEL,', TEMPLATE.read_text())


if __name__ == '__main__':
    unittest.main()
