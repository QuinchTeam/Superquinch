"""Assemble and verify offline. The separate authorization check only reads GitHub."""
import argparse
from datetime import date
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import distribution as dist
from distribution import require
import package


REPO = "QuinchTeam/Superquinch"
NATIVE = {"native-ubuntu-latest": dist.LINUX, "native-macos-latest": dist.MAC,
          "native-windows-latest": dist.WINDOWS}


def entries(directory):
    require(stat.S_ISDIR(directory.lstat().st_mode), "expected a direct directory")
    return {p.name for p in directory.iterdir()}


def checksum(digest, name):
    require(dist.DIGEST.fullmatch(digest), "invalid artifact digest")
    return f"{digest}  {name}\n".encode()


def assemble(native, output, version, revision):
    """Accept exactly one pair of files per native job. Never execute either one."""
    require(entries(native) == set(NATIVE), "incomplete or unexpected native jobs")
    output.mkdir(mode=0o700)
    lines = {}
    for job, target in NATIVE.items():
        name = dist.filename(version, target)
        children = entries(native / job)
        require(len(children) == 1, "expected one native result per job")
        digest = children.pop()
        line = checksum(digest, name)
        directory = native / job / digest
        require(entries(directory) == {name, name + ".sha256"}, "unexpected native files")
        require(dist.regular(directory / (name + ".sha256"), 512) == line, "checksum file mismatch")
        data = dist.regular(directory / name, dist.MAX_ARCHIVE)
        require(dist.sha(data) == digest, "native archive digest mismatch")
        with (output / name).open("xb") as archive:
            archive.write(data)
        lines[name] = line
    sums = b"".join(lines[name] for name in sorted(lines))
    with (output / "SHA256SUMS").open("xb") as manifest:
        manifest.write(sums)
    digest = dist.sha(sums)
    check(output, digest, version, revision)
    return digest


def check(candidate, digest, version, revision):
    """Bind freshly downloaded bytes to the precise reviewed three-archive set."""
    expected = {dist.filename(version, t): t for t in NATIVE.values()}
    require(entries(candidate) == set(expected) | {"SHA256SUMS"}, "incomplete or extra artifacts")
    sums = dist.regular(candidate / "SHA256SUMS", 2048)
    require(dist.sha(sums) == digest, "aggregate digest mismatch")
    lines = sums.splitlines()
    require(len(lines) == len(expected), "invalid checksum count")
    for line, name in zip(lines, sorted(expected), strict=True):
        sha = line[:64].decode("ascii")
        require(line + b"\n" == checksum(sha, name), "incorrect checksum entry")
        dist.verify(candidate / name, sha, expected[name], version=version, commit=revision)
    require(sums == b"".join(line + b"\n" for line in lines), "noncanonical checksum file")


def approval(version, revision, digest):
    require(dist.DIGEST.fullmatch(digest), "invalid aggregate digest")
    return f"approve v{version} {revision} {digest}"


def context(env, version, revision):
    require(env["GITHUB_REPOSITORY"] == REPO and env["GITHUB_REF"] == "refs/heads/main"
            and env["GITHUB_EVENT_NAME"] == "workflow_dispatch" and env["GITHUB_RUN_ATTEMPT"] == "1",
            "publication requires a fresh manual dispatch on upstream main")
    require(env["GITHUB_SHA"] == env["EXPECTED_SHA"] == env["RELEASE_SHA"] == revision
            and dist.COMMIT.fullmatch(revision), "unapproved revision")
    require(dist.VERSION.fullmatch(version) and env["RELEASE_TAG"] == "v" + version,
            "tag must match the reviewed version")
    if not version.startswith("0."):
        require(env.get("STABLE_SHA") == revision, "missing stable approval")


def reviewers(environment):
    require(environment["name"] == "release" and type(environment["id"]) is int,
            "wrong or absent release environment")
    rules = [r for r in environment["protection_rules"] if r["type"] == "required_reviewers"]
    require(len(rules) == 1 and rules[0]["prevent_self_review"] is True,
            "require independent reviewers before starting the release job")
    people = {item["reviewer"]["id"] for item in rules[0]["reviewers"] if item["type"] == "User"}
    require(people and all(type(uid) is int and uid > 0 for uid in people),
            "configure at least one individual release reviewer")
    return people


def approved(environment, history, env, comment):
    people = reviewers(environment)
    actors = {env["GITHUB_ACTOR"].casefold(), env["GITHUB_TRIGGERING_ACTOR"].casefold()}
    relevant = [item for item in history if any(e["id"] == environment["id"] and e["name"] == "release"
                for e in item["environments"])]
    require(len(relevant) == 1, "need a single recorded deployment review for this run")
    item = relevant[0]
    user = item["user"]
    require(item["state"] == "approved" and item["comment"] == comment
            and user["type"] == "User" and user["id"] in people
            and user["login"].casefold() not in actors,
            "missing independent approval of the exact candidate")


def github(resource):
    # Read only. Never pass a token via argv or relay private error output.
    result = subprocess.run(["gh", "api", "--method", "GET", f"repos/{REPO}/{resource}"],
                            timeout=30, check=True, capture_output=True)
    return json.loads(result.stdout)


def authorize(env, version, revision, digest):
    context(env, version, revision)
    heading = next((line for line in (package.ROOT / "CHANGELOG.md").read_text("utf-8").splitlines()
                    if line.startswith("## ")), "")
    prefix = f"## {version} · "
    try:
        dated = date.fromisoformat(heading.removeprefix(prefix))
    except ValueError:
        raise ValueError("update and review the changelog before publication") from None
    require(heading == prefix + dated.isoformat(), "changelog version or date is invalid")
    tag = env["RELEASE_TAG"]
    ref = f"refs/tags/{tag}"
    require(package.git("rev-parse", "--verify", ref + "^{commit}").strip() == revision,
            "tag does not select checked-out source")
    remote = github(f"git/ref/tags/{tag}")
    require(remote["ref"] == ref and remote["object"]["sha"] ==
            package.git("rev-parse", "--verify", ref).strip(), "remote tag changed")
    environment = github("environments/release")
    if digest is None:
        reviewers(environment)
    else:
        run = env["GITHUB_RUN_ID"]
        require(run.isascii() and run.isdecimal(), "invalid workflow run")
        history = github(f"actions/runs/{run}/approvals")
        approved(environment, history, env, approval(version, revision, digest))


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(required=True, dest="command")
    build = commands.add_parser("assemble")
    build.add_argument("--native", type=Path, required=True)
    build.add_argument("--output", type=Path, required=True)
    check_args = commands.add_parser("check")
    check_args.add_argument("--candidate", type=Path, required=True)
    check_args.add_argument("--sha256", required=True)
    commands.add_parser("authorize").add_argument("--sha256", help="also require recorded approval")
    args = parser.parse_args()
    revision, clean = package.source()
    require(clean and revision == os.environ.get("GITHUB_SHA", revision),
            "use a clean checkout of the exact revision")
    version = package.version()
    if args.command == "assemble":
        print(assemble(args.native, args.output, version, revision))
    elif args.command == "check":
        check(args.candidate, args.sha256, version, revision)
        print(approval(version, revision, args.sha256))
    else:
        authorize(os.environ, version, revision, args.sha256)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, AttributeError,
            zipfile.BadZipFile, subprocess.SubprocessError) as exc:
        sys.exit(f"release check failed: {exc}")
