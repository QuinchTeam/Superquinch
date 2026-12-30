#!/usr/bin/env python3
"""Check a local release ZIP and print a blocked, offline ACP Registry rehearsal."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import zipfile
import zlib
from pathlib import Path


HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import distribution as dist
from distribution import require


REPOSITORY = "https://github.com/QuinchTeam/Superquinch"
ICON_SHA256 = "c3175f31313f6047a15b44e45af034ba66f813a545457e6d7ae19d197bb31c31"
PLATFORMS = {
    dist.LINUX: "linux-x86_64",
    dist.MAC: "darwin-aarch64",
    dist.WINDOWS: "windows-x86_64",
}


def package(path, expected_digest):
    target = dist.host()
    actual = expected_digest.lower()
    manifest, _ = dist.verify(path, actual, target)
    version = manifest["version"]
    platform_id = PLATFORMS[target]
    executable, _ = dist.executables(target)
    return {
        "id": "superquinch",
        "name": "Superquinch",
        "version": version,
        "description": "Coordinates approved local coding harnesses through a separate daemon.",
        "repository": REPOSITORY,
        "license": "MIT",
        "license_url": f"{REPOSITORY}/blob/main/LICENSE",
        "distribution": {
            "binary": {
                platform_id: {
                    "archive": f"https://example.invalid/releases/download/v{version}/{path.name}",
                    "sha256": actual,
                    "cmd": f"./{executable}",
                    "args": ["acp", "--profile", "dev", "--repository", "demo"],
                }
            }
        },
    }


def validate(entry):
    icon = (HERE / "icon.svg").read_bytes()
    require(hashlib.sha256(icon).hexdigest() == ICON_SHA256,
            "unreviewed Registry icon, check geometry, color and active content")
    node = shutil.which("node")
    require(node, "install the project's pinned Node.js toolchain")
    env = {"SystemRoot": os.environ["SystemRoot"]} if os.name == "nt" else {}
    result = subprocess.run(
        [node, str(HERE / "schema.cjs")], input=json.dumps(entry).encode(),
        cwd=HERE, env=env, timeout=15, check=False, capture_output=True,
    )
    if result.returncode:
        detail = result.stderr.decode("utf-8", "replace").strip().splitlines()
        if detail and detail[0].startswith("Invalid Registry entry"):
            raise ValueError(detail[0])
        raise ValueError("schema validation failed, check schema pin and cargo xtask setup")


def prepare(path, expected_digest):
    entry = package(path, expected_digest)
    validate(entry)
    return {
        "candidate": entry,
        "eligibility": {
            "status": "blocked",
            "submission_allowed": False,
            "reasons": [
                "The bridge offers no Agent Auth or Terminal Auth method.",
                "The profile and repository selectors are local test fixtures.",
                "The download URL uses example.invalid. Public availability is unverified.",
                "Publication requires separate human authorization.",
            ],
        },
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("archive", type=Path, help="trusted ZIP built for this host")
    parser.add_argument("--sha256", required=True, help="independently trusted archive SHA-256")
    args = parser.parse_args()
    print(json.dumps(prepare(args.archive, args.sha256), indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, NotImplementedError, subprocess.TimeoutExpired,
            zipfile.BadZipFile, zlib.error) as error:
        sys.exit(f"Registry rehearsal failed: {error}")
