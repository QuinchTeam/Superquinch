#!/usr/bin/env python3
"""Exercise a trusted Superquinch CLI and disposable fake daemon. No provider accounts."""

import argparse
import hashlib
import json
import math
import os
import platform
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from collections import defaultdict
from contextlib import contextmanager
from pathlib import Path


TIMEOUT = 30  # Hung-process guard in seconds, never a performance target.
PROMPT = "Count these words."


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def elapsed(start):
    return (time.perf_counter_ns() - start) / 1_000_000


def summary(values):
    ordered = sorted(values)
    return {
        "samples": len(ordered),
        "min": round(ordered[0], 3),
        "median": round(statistics.median(ordered), 3),
        "p95": round(ordered[math.ceil(len(ordered) * 0.95) - 1], 3),
        "max": round(ordered[-1], 3),
    }


def checksum(binary):
    digest = hashlib.sha256()
    with binary.open("rb") as source:
        for block in iter(lambda: source.read(256 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def storage(root):
    sizes = {}
    for suffix, name in (("", "database"), ("-wal", "wal"), ("-shm", "shm")):
        path = root / ("state.sqlite3" + suffix)
        sizes[name] = path.stat().st_size if path.exists() else 0
    require(sizes["database"] > 0, "missing state database")
    return {**sizes, "total": sum(sizes.values())}


def resources(pid):
    if sys.platform != "linux":
        return {"available": False, "reason": "RSS, descriptors and descendants require Linux procfs"}

    root = Path("/proc") / str(pid)
    fields = dict(line.split(":", 1) for line in (root / "status").read_text().splitlines())
    # Every descendant tree must begin with a direct child of one of the daemon's threads.
    for thread in (root / "task").iterdir():
        try:
            children = (thread / "children").read_text().split()
        except FileNotFoundError:
            if thread.exists():
                raise
            continue  # A transient thread exited.
        require(not children, "daemon still owns a child after completing the request")
    return {
        "available": True,
        "rss_kib": int(fields["VmRSS"].split()[0]),
        "peak_rss_kib": int(fields["VmHWM"].split()[0]),
        "descriptors": len(list((root / "fd").iterdir())),
        "descendants": 0,
    }


def check_descriptors(before, now, turn):
    if before["available"]:
        baseline, observed = before["descriptors"], now["descriptors"]
        require(observed <= baseline,
                f"open descriptors grew from {baseline} to {observed} after turn {turn}")


class Fixture:
    def __init__(self, binary, root):
        self.root = root
        self.store = root / "state"
        self.command = [str(binary), "--data-dir", str(self.store), "--json"]
        self.env = {key: str(root) for key in (
            "HOME", "TMPDIR", "TEMP", "TMP", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
        )}
        if os.name == "nt":
            self.env["SystemRoot"] = os.environ["SystemRoot"]

    def invoke(self, command, body=b""):
        return subprocess.run(
            command, cwd=self.root, env=self.env, input=body,
            capture_output=True, timeout=TIMEOUT, check=False,
        )

    def rpc(self, *args, body=b"", starting=False):
        result = self.invoke([*self.command, *args], body)
        if result.returncode:
            try:
                code = json.loads(result.stderr)["code"]
            except (ValueError, KeyError, TypeError):
                code = None
            if starting and code == -32090:
                return None
            raise RuntimeError(f"{args[0]} {args[1]} failed (exit {result.returncode}, code {code})")
        return json.loads(result.stdout)

    @contextmanager
    def daemon(self, timings, metric):
        started = time.perf_counter_ns()
        child = subprocess.Popen(
            [*self.command, "daemon", "run"], cwd=self.root, env=self.env,
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            start_new_session=os.name == "posix",
        )
        try:
            delay = 0.001
            while True:
                require(child.poll() is None, "daemon exited during startup")
                require(elapsed(started) < TIMEOUT * 1000, "daemon readiness timeout")
                status = self.rpc("daemon", "status", starting=True)
                if status is not None:
                    break
                # Bound client churn during slow startup. Exit wakes the wait immediately.
                try:
                    child.wait(timeout=delay)
                except subprocess.TimeoutExpired:
                    delay = min(delay * 2, 0.1)
            require(status["pid"] == child.pid, "daemon PID mismatch")
            timings[metric].append(elapsed(started))
            try:
                yield status
            finally:
                require(child.poll() is None, "daemon exited before stop")
                require(self.rpc("daemon", "stop")["type"] == "stopping", "shutdown refused")
                require(child.wait(timeout=TIMEOUT) == 0, "unclean daemon exit")
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()

    def snapshot(self, pid):
        status = self.rpc("daemon", "status")
        require(status["pid"] == pid, "lost the original daemon")
        return {
            "cursor": status["cursor"],
            "storage_bytes": storage(self.store),
            "process": resources(pid),
        }

    def turn(self, lead, worker, timings):
        started = time.perf_counter_ns()
        sent = self.rpc("message", "send", lead, worker, PROMPT)
        timings["message_send"].append(elapsed(started))
        task = self.rpc("task", "assign", worker, "count")["task"]
        result = self.rpc("task", "execute", worker, task)
        timings["send_to_receipt"].append(elapsed(started))
        require(result["type"] == "completed" and result["task"] == task, "wrong task result")
        require(result["output"] == "words=3 lines=1 bytes=18", "unexpected word count")
        require(result["acknowledged_through"] == sent["message"], "missing delivery receipt")
        return result

    def query(self, session, word, ids, timings=None):
        started = time.perf_counter_ns()
        packet = self.rpc("memory", "search", session, word)["packet"]
        if timings is not None:
            timings["fts_search"].append(elapsed(started))
        require(packet["ids"] == ids, "memory recall returned unexpected fact IDs")
        if ids:
            require(word in packet["text"], "recalled fact lost its body")

    def idle(self, lead, worker):
        rows = self.rpc("session", "list")["sessions"]
        require({s["id"] for s in rows} == {lead, worker}, "session set changed")
        require(all(s["queued"] == 0 and s["state"] == "idle" and s["task"] is None
                    for s in rows), "work remained pending")


def workload(fixture, options, timings, status):
    pid = status["pid"]
    snapshots = {"empty": fixture.snapshot(pid)}
    rpc = fixture.rpc
    profile = rpc("profile", "register", "dev", "--provider", "fake")
    require(profile["provider"] == "fake", "unexpected provider")
    lead = rpc("session", "create", "dev")["session"]
    worker = rpc("session", "create", "dev", "--parent", lead)["session"]
    for session in (lead, worker):
        rpc("memory", "bind", session, "--project", "bench", "--workspace", "test")
    facts = []
    for index in range(options.facts):
        word = f"marker{index:04d}"
        fact = rpc("memory", "add", lead, "--kind", "contract", "--source", "QNC-092",
                   body=f"Use codebook {word}".encode())
        facts.append((word, fact["fact"]))
    require(len({fact for _, fact in facts}) == len(facts), "duplicated fact ID")
    snapshots["seeded"] = fixture.snapshot(pid)

    # Prime the worker and FTS path before comparing quiescent descriptor counts.
    first_word, first_id = facts[0]
    fixture.query(lead, first_word, [first_id])
    fixture.query(worker, first_word, [])
    fixture.query(lead, "absent", [])
    fixture.turn(lead, worker, defaultdict(list))
    fixture.idle(lead, worker)
    before = snapshots["before"] = fixture.snapshot(pid)
    event_step = before["cursor"] - snapshots["seeded"]["cursor"]
    require(event_step > 0, "fake turn produced no events")

    for index in range(options.iterations):
        result = fixture.turn(lead, worker, timings)
        word, fact = facts[index % len(facts)]
        fixture.query(lead, word, [fact], timings)
        check_descriptors(before["process"], resources(pid), index + 1)
    fixture.idle(lead, worker)
    after = snapshots["after"] = fixture.snapshot(pid)
    check_descriptors(before["process"], after["process"], options.iterations)
    require(after["cursor"] - before["cursor"] == event_step * options.iterations,
            "unexpected event growth during repeated turns")
    return snapshots, lead, worker, result, first_word, first_id


def benchmark(options):
    timings = defaultdict(list)
    digest = checksum(options.binary)
    for sample in range(options.samples):
        parent = "/private/tmp" if sys.platform == "darwin" else None
        with tempfile.TemporaryDirectory(prefix="sq-b-", dir=parent) as directory:
            fixture = Fixture(options.binary, Path(directory).resolve())
            if sample == 0:
                version = fixture.invoke([str(options.binary), "--version"])
                require(version.returncode == 0, "cannot determine CLI version")
            with fixture.daemon(timings, "fresh_start") as status:
                require(status["cursor"] == 0, "nonempty fresh store")
            with fixture.daemon(timings, "warm_start") as status:
                require(status["cursor"] == 0, "empty restart recorded work")
                if sample + 1 != options.samples:
                    continue
                snapshots, lead, worker, result, word, fact = workload(
                    fixture, options, timings, status,
                )
            closed = storage(fixture.store)
            with fixture.daemon(timings, "populated_start") as status:
                require(status["cursor"] == snapshots["after"]["cursor"], "lost event cursor")
                fixture.idle(lead, worker)
                require(fixture.rpc("task", "result", result["task"]) == result,
                        "saved task receipt changed after restart")
                fixture.query(lead, word, [fact])
                fixture.query(worker, word, [])
    require(checksum(options.binary) == digest, "CLI changed during the benchmark")
    before, after = snapshots["before"], snapshots["after"]
    growth = {
        "events": after["cursor"] - before["cursor"],
        "live_storage_bytes": after["storage_bytes"]["total"] - before["storage_bytes"]["total"],
    }
    if after["process"]["available"]:
        growth["rss_kib"] = after["process"]["rss_kib"] - before["process"]["rss_kib"]
    return {
        "cli": version.stdout.decode().strip(),
        "binary_sha256": digest,
        "system": [platform.system(), platform.release(), platform.machine()],
        "python": platform.python_version(),
        "workload": {"iterations": options.iterations, "facts": options.facts},
        "elapsed_ms": {key: summary(samples) for key, samples in timings.items()},
        "snapshots": snapshots,
        "growth": growth,
        "closed_storage_bytes": closed,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True, help="absolute path to a trusted CLI")
    parser.add_argument("--samples", type=int, default=3, help="fresh and warm startup pairs (1–10)")
    parser.add_argument("--iterations", type=int, default=20, help="measured turns (1–512)")
    parser.add_argument("--facts", type=int, default=20, help="private FTS records (1–128)")
    options = parser.parse_args()
    if not (1 <= options.samples <= 10 and 1 <= options.iterations <= 512
            and 1 <= options.facts <= 128):
        parser.error("workload outside the documented bounds")
    if not (options.binary.is_absolute() and options.binary.is_file()
            and os.access(options.binary, os.X_OK)):
        parser.error("--binary requires an absolute path to a trusted executable")
    options.binary = options.binary.resolve()

    def stop(_number, _frame):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, stop)
    print(json.dumps(benchmark(options), indent=2))


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit("benchmark interrupted")
    except (OSError, RuntimeError, subprocess.TimeoutExpired, ValueError, TypeError, KeyError) as exc:
        sys.exit(f"benchmark failed: {exc}")
