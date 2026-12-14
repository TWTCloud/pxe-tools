#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-3.0-only
"""Serve page bodies obtained through the packaged console's real setup session."""

from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys


directory = Path(sys.argv[1])
inventory = (directory / "inventory.html").read_text(encoding="utf-8")
scroll_check = """<script>
window.addEventListener('load', () => {
  const bar = document.querySelector('.masthead');
  const title = document.querySelector('main h1');
  const barStyle = getComputedStyle(bar);
  const gap = parseFloat(barStyle.top);
  const before = getComputedStyle(bar, '::before');
  document.querySelector('main').style.minHeight = '150vh';
  window.scrollTo(0, title.getBoundingClientRect().bottom + scrollY - gap - 5);
  const edge = bar.getBoundingClientRect().top;
  const rect = title.getBoundingClientRect();
  if (gap > 0 && Math.abs(gap - edge) < 1 && rect.top < 0 && rect.bottom > edge) {
    const canvas = getComputedStyle(document.body).backgroundColor;
    if (before.content !== 'none' && parseFloat(before.height) >= edge
        && before.backgroundColor === canvas
        && (before.bottom === '100%' || Math.abs(parseFloat(before.bottom) - bar.clientHeight) < 1)) {
      document.documentElement.dataset.headerScroll = 'pass';
    }
  }
});
</script>"""
(directory / "inventory-scroll.html").write_text(
    inventory.replace("</body>", scroll_check + "</body>"), encoding="utf-8"
)

overview = directory / "overview.html"
overview_check = """<script>
window.addEventListener('load', () => {
  const heading = document.getElementById('overview-first-steps');
  const panel = heading.closest('section');
  const style = getComputedStyle(panel);
  if (parseFloat(style.paddingInlineStart) >= 16 && parseFloat(style.paddingBlockStart) >= 16
      && parseFloat(getComputedStyle(heading).marginBlockStart) === 0) {
    document.documentElement.dataset.firstStepsSpacing = 'pass';
  }
});
</script>"""
overview.write_text(
    overview.read_text(encoding="utf-8").replace("</body>", overview_check + "</body>"),
    encoding="utf-8",
)

handler = partial(SimpleHTTPRequestHandler, directory=directory)
with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
    print(server.server_port, flush=True)
    server.serve_forever()
