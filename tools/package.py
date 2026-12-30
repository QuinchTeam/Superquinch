"""Assemble, inspect and exercise the current native Superquinch build offline."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import zipfile

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parent
sys.path.insert(0, str(TOOLS))
import distribution as dist
import notices
import upgrade


def git(*args):
    result = subprocess.run(["git", *args], check=True, cwd=ROOT, capture_output=True, timeout=30)
    return result.stdout.decode("utf-8")


def version():
    workspace = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]
    shell = tomllib.loads((ROOT / "apps/desktop/src-tauri/Cargo.toml").read_text("utf-8"))["package"]
    frontend = json.loads((ROOT / "apps/desktop/package.json").read_text("utf-8"))
    value = workspace["version"]
    dist.require(value == shell["version"] == frontend["version"], "package versions differ")
    dist.require(workspace["license"] == shell["license"] == "MIT", "review project licensing")
    return value


def source():
    return (git("rev-parse", "--verify", "HEAD").strip(),
            not git("status", "--porcelain=v1", "--untracked-files=normal"))


def local_file(relative, limit):
    path = ROOT / relative
    dist.require(path.parent.resolve(strict=True) == path.parent, "redirected package input")
    return dist.regular(path, limit)


def output_directory(path):
    dist.require(path.parent.resolve(strict=True) == path.parent, "redirected package parent")
    path.mkdir(mode=0o700, exist_ok=True)
    dist.require(path.resolve(strict=True) == path, "redirected package directory")


def inputs(target):
    # Only tracked documentation and a fixed set of payloads may enter a ZIP.
    # No glob over target/, local configuration, provider homes or repositories.
    docs = git("ls-files", "--cached", "-z", "--", "docs").split("\0")
    names = {name for name in docs if name.endswith(".md")} | dist.DOCUMENTS
    cli, desktop = dist.executables(target)
    dist.layout([*names, cli, desktop], target)
    files = {name: local_file(name, 1024 * 1024) for name in names
             if name != "THIRD-PARTY-NOTICES.txt"}
    home = Path(os.environ["CARGO_HOME"]) if "CARGO_HOME" in os.environ else Path.home() / ".cargo"
    files["THIRD-PARTY-NOTICES.txt"] = notices.build(ROOT, home / "registry/cache")
    for name, build in ((cli, "target/release"), (desktop, "target/desktop/release")):
        files[name] = local_file(Path(build) / name, dist.limit(name, (cli, desktop)))
    return files


def exercise(files, target, release):
    parent = "/private/tmp" if sys.platform == "darwin" else None
    with tempfile.TemporaryDirectory(prefix="sq-install-", dir=parent) as directory:
        root = Path(directory).resolve()
        destination = root / "application"
        dist.install(files, destination, target)
        cli, desktop = (destination / name for name in dist.executables(target))
        fixture = upgrade.Fixture(cli, root)
        for executable in [cli, desktop]:
            result = fixture.invoke([str(executable), "--version"])
            # A GUI subsystem executable on Windows may have no stdout.
            dist.require(result.returncode == 0 and
                         ((executable == desktop and target == dist.WINDOWS and not result.stdout)
                          or result.stdout.decode().strip().endswith(" " + release)),
                         "installed program failed version check")
        demo = fixture.invoke([str(cli), "demo", "--json"])
        dist.require(demo.returncode == 0, "installed demo failed")
        snapshot = json.loads(demo.stdout)["snapshot"]
        dist.require(len(snapshot["sessions"]) == 3 and snapshot["events"][-1]["type"] == "stopped"
                     and sum(e["type"] == "message_acknowledged" for e in snapshot["events"]) == 4,
                     "demo did not complete all acknowledgments")
        report = upgrade.rehearse(cli, cli, root, memory=True)
        # Uninstall only these unpacked files. Durable state lives elsewhere.
        original = root / "original/state/state.sqlite3"
        before = upgrade.checksum(original)
        shutil.rmtree(destination)
        dist.require(not destination.exists() and upgrade.checksum(original) == before,
                     "removal affected the private store")
        return report


def registry(path, digest):
    result = subprocess.run(
        [sys.executable, "-I", "-B", str(TOOLS / "registry/prepare.py"), str(path),
         "--sha256", digest], cwd=ROOT, stdout=subprocess.PIPE, timeout=30, check=True)
    eligibility = json.loads(result.stdout)["eligibility"]
    dist.require(eligibility["status"] == "blocked" and eligibility["submission_allowed"] is False,
                 "registry eligibility changed, review the distribution policy")


def save(directory, name, data, digest):
    # Content-addressed output preserves older builds. Identical retries are safe.
    output_directory(directory)
    for leaf, content in [(name, data), (name + ".sha256", f"{digest}  {name}\n".encode())]:
        path = directory / leaf
        try:
            notices.publish(path, content)
        except FileExistsError:
            dist.require(dist.regular(path, len(content)) == content, "existing output is inconsistent")


def build(*, test_install=False):
    target = dist.host()
    release = version()
    name = dist.filename(release, target)
    revision, clean = source()
    expected = os.environ.get("SUPERQUINCH_PACKAGE_COMMIT")
    if expected is not None:
        dist.require(clean and revision == expected, "packaging requires the exact clean revision")
    files = inputs(target)
    if test_install:
        # CI exercises the same installed files, without writing ZIPs or
        # persisting artifacts in a checkout, cache or workflow upload.
        dist.manifest(files, target, release, revision, clean)
        exercise(files, target, release)
        dist.require(source() == (revision, clean), "source changed during rehearsal")
        print(f"Verified temporary installation of {release} on {target} at {revision}")
        return
    data = dist.encode(files, target, release, revision, clean)
    digest = dist.sha(data)
    with tempfile.TemporaryDirectory(prefix="sq-zip-") as directory:
        path = Path(directory) / name
        path.write_bytes(data)
        meta, inspected = dist.verify(path, digest, target, version=release)
        dist.require(meta["commit"] == revision and meta["clean"] == clean, "source changed")
        dist.require(all(inspected[k] == value for k, value in files.items()), "packed bytes changed")
        registry(path, digest)
        exercise(inspected, target, release)
    dist.require(source() == (revision, clean), "source changed during packaging")
    directory = ROOT / "target/packages"
    output_directory(directory)
    save(directory / digest, name, data, digest)
    print(json.dumps({"archive": str(directory / digest / name), "sha256": digest, "clean": clean,
                      "commit": revision, "target": target, "version": release,
                      "installation": "verified", "registry": "blocked"}, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--test-install", action="store_true", help="exercise files without creating a ZIP")
    try:
        build(test_install=parser.parse_args().test_install)
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, zipfile.BadZipFile,
            subprocess.SubprocessError) as exc:
        sys.exit(f"package failed: {exc}")
