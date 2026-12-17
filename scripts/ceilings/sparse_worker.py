import json
import sys
import time

import numpy as np
from inverse import complete, planets, windows

for line in sys.stdin:
    t = time.monotonic()
    paths = [np.array(p) for p in json.loads(line)]
    if not any(len(p) > 4 for p in paths):
        print("[]", flush=True)
        continue
    nodes, y = windows(paths)
    take = np.linspace(0, len(y) - 1, min(len(y), 300)).astype(int)
    q = complete(nodes[:, take], y[take], np.empty((0, 3)), 32)
    print(json.dumps(planets(q)), flush=True)
    print("FIT", len(paths), len(q), time.monotonic() - t, file=sys.stderr, flush=True)
