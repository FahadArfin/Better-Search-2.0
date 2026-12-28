"""Compare first-page CLI latency on two existing C: and E: indexes."""
import csv
import os
from pathlib import Path
import random
import sqlite3
import statistics
import subprocess
import sys
import time

QUERIES = ("js", "config", "readme", "project", "setup", ".pdf", ".mp4",
           "package.json", "kernel32.dll", "explorer.exe", "notepad.exe",
           "bsnomatch9f31x")
MODES = ("default", "name")
ROUNDS = 10


def check_indexes(es):
    db = Path(os.environ["LOCALAPPDATA"]) / "BetterSearch/index-v2.sqlite"
    with sqlite3.connect(db.as_uri() + "?mode=ro", uri=True) as conn:
        n, _, roots = conn.execute("select * from stats").fetchone()
        if set(roots.upper().split(", ")) != {"C:\\", "E:\\"}:
            raise ValueError("Expected Better Search roots C and E")

    def count(*args):
        return int(subprocess.check_output([es, "-get-result-count", *args]))

    if count("!C:\\ !E:\\") or not count("C:\\") or not count("E:\\"):
        raise ValueError("Expected Everything roots C and E")
    print("Index sizes", n, count(), flush=True)


def measure(command, query):
    start = time.perf_counter_ns()
    result = subprocess.run(command, capture_output=True, check=True, timeout=90)
    elapsed = time.perf_counter_ns() - start
    paths = result.stdout.splitlines()
    if len(paths) > 200 or any(
        p[:3].upper() not in (b"C:\\", b"E:\\")
        or query.encode() not in p.rstrip(b"\\").split(b"\\")[-1].lower()
        for p in paths
    ):
        raise ValueError("Unexpected result scope or filename")
    if bool(paths) == (query == QUERIES[-1]):
        raise ValueError("Unexpected empty or nonempty result")
    return elapsed, len(paths)


def run(bs, es, output):
    check_indexes(es)
    rng = random.Random(417)
    cases = [(m, q) for m in MODES for q in QUERIES]
    rows = []
    for lap in range(ROUNDS + 1):
        rng.shuffle(cases)
        for mode, q in cases:
            commands = {
                "bs": [bs, "find", q + (" sort:name" if mode == "name" else "")],
                "es": [es, "-n", "200"] + (["-sort", "name"] if mode == "name" else []) + [q],
            }
            order = ("bs", "es") if (lap + QUERIES.index(q)) % 2 else ("es", "bs")
            pair = {key: measure(commands[key], q) for key in order}
            if lap:
                rows.append((lap, mode, q, order[0], *pair["bs"], *pair["es"]))
        print("Completed", lap, flush=True)
    check_indexes(es)
    with open(output, "x", newline="", encoding="ascii") as stream:
        writer = csv.writer(stream)
        writer.writerow(("round", "order", "query", "first", "bs_ns", "bs_rows",
                         "es_ns", "es_rows"))
        writer.writerows(rows)


def summarize(path):
    with open(path, encoding="ascii") as stream:
        data = list(csv.DictReader(stream))
    for mode in MODES:
        for query in (*QUERIES, "overall"):
            rows = [r for r in data if r["order"] == mode and
                    (query == "overall" or r["query"] == query)]
            print(mode, query, end=" ")
            for app in ("bs", "es"):
                times = sorted(int(r[app + "_ns"]) / 1e6 for r in rows)
                counts = sorted({int(r[app + "_rows"]) for r in rows})
                print(f"{statistics.median(times):.2f} / {times[-(len(times)//20)-1]:.2f} {counts}", end=" ")
            print()


if __name__ == "__main__":
    if len(sys.argv) == 4:
        run(*sys.argv[1:])
    elif len(sys.argv) != 2:
        sys.exit("Usage: search.py [bs.exe es.exe] results.csv")
    summarize(sys.argv[-1])
