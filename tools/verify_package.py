"""Verify a host ZIP against an independently trusted SHA-256. Never run or extract it."""
import argparse
import json
from pathlib import Path
import sys
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import distribution as dist


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--commit", help="require a clean build of this exact source revision")
    args = parser.parse_args()
    manifest, _ = dist.verify(args.archive, args.sha256.lower(), dist.host(), commit=args.commit)
    print(json.dumps({field: manifest[field] for field in ("version", "target", "clean", "commit")}))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, zipfile.BadZipFile) as error:
        sys.exit(f"verification failed: {error}")
