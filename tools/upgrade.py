#!/usr/bin/env python3
"""Rehearse a fake-only upgrade and rollback between two trusted local executables."""
import argparse
from collections import defaultdict
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

bench = runpy.run_path(str(Path(__file__).with_name("benchmark.py")))
Fixture, checksum, require = (bench[name] for name in ("Fixture", "checksum", "require"))


def seed(fixture, memory):
    rpc = fixture.rpc
    rpc("profile", "register", "upgrade")
    lead = rpc("session", "create", "upgrade")["session"]
    worker = rpc("session", "create", "upgrade", "--parent", lead)["session"]
    result = fixture.turn(lead, worker, defaultdict(list))
    fact = None
    if memory:
        rpc("memory", "bind", lead)
        rpc("memory", "bind", worker)
        fact = rpc("memory", "add", lead, "--kind", "contract", "--source", "QNC-095",
                   body=b"Preserve the migrationmarker contract")["fact"]
    queued = rpc("message", "send", lead, worker, "resume me")["message"]
    task = rpc("task", "assign", worker, "count")["task"]
    return lead, worker, result, fact, queued, task, rpc("session", "list"), rpc("session", "history")


def compare(fixture, proof):
    lead, worker, result, fact, _, _, sessions, history = proof
    rpc = fixture.rpc
    require(rpc("session", "list") == sessions, "sessions changed")
    require(rpc("session", "history") == history, "audit history changed")
    require(rpc("task", "result", result["task"]) == result, "execution receipt changed")
    if fact is not None:
        fixture.query(lead, "migrationmarker", [fact])
        fixture.query(worker, "migrationmarker", [])


def prepare(fixture, lead, worker):
    message = fixture.rpc("message", "send", lead, worker, "queued once")["message"]
    spec = {"tasks": [{"label": "after", "session": worker, "instruction": "count"}]}
    plan = fixture.rpc("plan", "submit", "--paused", "-", body=json.dumps(spec).encode())["plan"]
    held = fixture.rpc("plan", "show", plan)
    require(not held["attempts"] and held["view"]["control"]["paused"], "unexpected dispatch")
    return message, held


def release(fixture, message, held):
    plan = held["plan"]
    require(fixture.rpc("plan", "show", plan) == held, "paused plan changed on restart")
    revision = str(held["view"]["control"]["revision"])
    fixture.rpc("plan", "resume", plan, "--revision", revision)
    done = fixture.rpc("plan", "wait", plan, "--timeout", "10")
    require(len(done["attempts"]) == 1, "expected exactly one resumed attempt")
    task = done["attempts"][0]["task"]
    result = fixture.rpc("task", "result", task)
    require(result["acknowledged_through"] == message
            and result["output"] == "words=2 lines=1 bytes=11", "lost or repeated queued input")


def rehearse(previous, candidate, root, memory):
    digests = [checksum(previous), checksum(candidate)]
    original, restored = root / "original", root / "restored"
    original.mkdir(mode=0o700)
    restored.mkdir(mode=0o700)
    old = Fixture(previous, original)
    new = Fixture(candidate, restored)
    backup = Fixture(candidate, original)
    archive = str(root / "archive")
    timers = defaultdict(list)
    with old.daemon(timers, "seed"):
        proof = seed(old, memory)
    source = old.store / "state.sqlite3"
    original_digest = checksum(source)
    report = backup.rpc("store", "backup", "--to", archive)
    verify = new.invoke([str(candidate), "--json", "store", "verify", "--from", archive])
    require(verify.returncode == 0 and json.loads(verify.stdout) == report, "verification mismatch")
    require(report == new.rpc("store", "restore", "--from", archive), "restore mismatch")
    require(report["unfinished_plans"] == 0, "unexpected plan")
    with new.daemon(timers, "upgrade"):
        compare(new, proof)
        lead, worker, _, _, message, task, _, _ = proof
        receipt = new.rpc("task", "execute", worker, task)
        require(receipt["acknowledged_through"] == message
                and receipt["output"] == "words=2 lines=1 bytes=9", "restored queue mismatch")
        new.idle(lead, worker)
        held = prepare(new, lead, worker)
    with new.daemon(timers, "restart"):
        require(new.rpc("task", "result", task) == receipt, "new receipt changed")
        release(new, *held)
        new.idle(lead, worker)
    require(checksum(source) == original_digest, "source changed before rollback")
    with old.daemon(timers, "rollback"):
        compare(old, proof)
    require([checksum(previous), checksum(candidate)] == digests, "binary changed during rehearsal")
    return {"previous_sha256": digests[0], "candidate_sha256": digests[1], "memory": memory,
            "report": report, "rollback": "verified"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("previous", "candidate"):
        parser.add_argument("--" + name, type=Path, required=True,
                            help="absolute path to a trusted Superquinch executable")
    parser.add_argument("--pre-memory", action="store_true",
                        help="omit fact seeding for binaries older than the memory feature")
    args = parser.parse_args()
    for path in (args.previous, args.candidate):
        if not path.is_absolute() or not path.is_file() or not os.access(path, os.X_OK):
            parser.error("both paths must be absolute and executable")
    # Leave room for rpc.sock on Darwin, where TMPDIR itself can be very long.
    parent = "/private/tmp" if sys.platform == "darwin" else None
    with tempfile.TemporaryDirectory(prefix="sq-u-", dir=parent) as tmp:
        print(json.dumps(rehearse(args.previous.resolve(), args.candidate.resolve(),
                                 Path(tmp).resolve(), not args.pre_memory), indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.TimeoutExpired) as error:
        sys.exit(f"upgrade failed: {error}")
