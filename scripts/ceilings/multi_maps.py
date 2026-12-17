"""Generate frozen sparse maps for the command verification experiment."""

import json
import sys
import time
from pathlib import Path

import numpy as np
from inverse import complete, planets, read, windows

if __name__ == "__main__":
    db, candidates, out = sys.argv[1:]
    paths = read(db)
    saved = json.loads(Path(candidates).read_text())
    result = {}
    for prev, n in [(5, 8), (12, 15), (24, 30), (44, 60)]:
        row = saved[str(n)]
        result[n] = {"fresh": row["fresh"], "extend": row["extend"]}
        for key, count, limit in [("prior", prev, 300), ("thin", n, 145)]:
            start = time.process_time()
            nodes, y = windows(paths[:count])
            take = np.linspace(0, len(y) - 1, min(len(y), limit)).astype(int)
            p = complete(nodes[:, take], y[take], np.empty((0, 3)), 32)
            result[n][key] = planets(p)
            print(n, key, time.process_time() - start)
    Path(out).write_text(json.dumps(result))
