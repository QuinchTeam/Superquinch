"""Versioned ZIP format shared by the builder, offline verifier and release gate."""
import hashlib
import io
import json
import os
import platform
import re
import stat
import sys
import zipfile

# The first three native qualification targets. No emulation or cross packaging.
LINUX = "x86_64-unknown-linux-gnu"
MAC = "aarch64-apple-darwin"
WINDOWS = "x86_64-pc-windows-msvc"
HOSTS = {("linux", "x86_64"): LINUX, ("darwin", "arm64"): MAC, ("win32", "amd64"): WINDOWS}
DOCUMENTS = {"README.md", "LICENSE", "SECURITY.md", "INSTALL.md", "CHANGELOG.md",
             "CONTRIBUTING.md", "GOVERNANCE.md", "THIRD-PARTY-NOTICES.txt"}
MAX_ARCHIVE = 256 * 1024 * 1024
MAX_FILES = 512
VERSION = re.compile(r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}")
COMMIT = re.compile(r"[0-9a-f]{40}")
DIGEST = re.compile(r"[0-9a-f]{64}")
RESERVED = re.compile(r"(?:com[1-9]|lpt[1-9]|con|nul|prn|aux)(?:\..*)?", re.IGNORECASE)


def require(condition, why):
    if not condition:
        raise ValueError(why)


def regular(path, limit):
    before = path.lstat()
    require(stat.S_ISREG(before.st_mode) and 0 < before.st_size <= limit,
            "expected a bounded, ordinary input file")
    with path.open("rb") as source:
        data = source.read(limit + 1)
        after = os.fstat(source.fileno())
    require(os.path.samestat(before, after) and len(data) == before.st_size == after.st_size
            and before.st_mtime_ns == after.st_mtime_ns, "input changed during read")
    return data


def sha(data):
    return hashlib.sha256(data).hexdigest()


def host():
    target = HOSTS.get((sys.platform, platform.machine().lower()))
    require(target is not None, "no package target for this host")
    if target == LINUX:
        require("CS_GNU_LIBC_VERSION" in os.confstr_names
                and (os.confstr("CS_GNU_LIBC_VERSION") or "").startswith("glibc "),
                "the Linux package requires glibc")
    return target


def executables(target):
    require(target in HOSTS.values(), "unknown platform")
    suffix = ".exe" if target == WINDOWS else ""
    return ("superquinch" + suffix, "superquinch-desktop" + suffix)


def filename(version, target):
    require(isinstance(version, str) and VERSION.fullmatch(version), "expected a numeric version")
    require(target in HOSTS.values(), "unknown platform")
    return f"superquinch-{version}-{target}.zip"


def native(data, target):
    # Reject stale cross-target outputs before executing a smoke check.
    if target == LINUX:
        return data.startswith(b"\x7fELF\x02\x01") and data[18:20] == b"\x3e\x00"
    if target == MAC:
        return data.startswith(b"\xcf\xfa\xed\xfe\x0c\x00\x00\x01")
    if target != WINDOWS:
        return False
    offset = int.from_bytes(data[60:64], "little")
    return data.startswith(b"MZ") and data[offset:offset + 6] == b"PE\0\0\x64\x86"


def layout(names, target):
    names = list(names)
    require(len(names) < MAX_FILES and len({n.lower() for n in names}) == len(names),
            "excessive, duplicate or case-colliding members")
    required = DOCUMENTS.union(executables(target))
    require(required.issubset(names), "incomplete payload")
    require("docs/implementation/recovery.md" in names, "recovery instructions missing")
    for name in names:
        if name in required:
            continue
        parts = name.split("/")
        require(len(name) <= 180 and parts[0] == "docs" and name.endswith(".md")
                and all(re.fullmatch(r"[A-Za-z0-9_-]+(?:\.md)?", part)
                        and not RESERVED.fullmatch(part) for part in parts)
                and not any("." in item for item in parts[:-1]), "unexpected or unsafe member")


def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n").encode()


def manifest(files, target, version, commit, clean):
    filename(version, target)
    require(isinstance(commit, str) and COMMIT.fullmatch(commit), "invalid source revision")
    require(type(clean) is bool, "invalid source status")
    layout(files, target)
    programs = executables(target)
    for name, body in files.items():
        require(0 < len(body) <= limit(name, programs), "invalid member size")
        if name in programs:
            require(native(body, target), "wrong executable architecture")
        else:
            body.decode("utf-8")
    return {"format": 1, "name": "superquinch", "target": target, "version": version,
            "commit": commit, "clean": clean,
            "files": {name: {"bytes": len(data), "sha256": sha(data)} for name, data in files.items()}}


def limit(name, programs):
    if name in programs:
        return 100 * 1024 * 1024
    if name == "THIRD-PARTY-NOTICES.txt":
        return 10_000_000
    return 1024 * 1024


def mode(name, programs):
    return stat.S_IFREG | (0o755 if name in programs else 0o644)


def encode(files, target, version, commit, clean):
    description = manifest(files, target, version, commit, clean)
    payload = dict(files, **{"manifest.json": canonical(description)})
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, "w", allowZip64=False) as archive:
        for name, data in sorted(payload.items()):
            entry = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = mode(name, executables(target)) << 16
            archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    return stream.getvalue()


def verify(path, expected, target, *, version=None, commit=None):
    """Authenticate bytes against an independently supplied digest before parsing."""
    require(isinstance(expected, str) and DIGEST.fullmatch(expected), "invalid archive SHA-256")
    data = regular(path, MAX_ARCHIVE)
    require(sha(data) == expected, "archive SHA-256 mismatch")
    programs = executables(target)
    with zipfile.ZipFile(io.BytesIO(data), "r") as archive:
        names = archive.namelist()
        require(not archive.comment and names.count("manifest.json") == 1, "invalid archive metadata")
        layout((n for n in names if n != "manifest.json"), target)
        for item in archive.infolist():
            require(item.orig_filename == item.filename and item.create_system == 3
                    and item.external_attr == mode(item.filename, programs) << 16
                    and not item.extra and not item.comment
                    and item.flag_bits == 0 and item.compress_type == zipfile.ZIP_DEFLATED
                    and 0 < item.file_size <= limit(item.filename, programs),
                    "invalid member type, permissions, encoding or size")
        require(sum(item.file_size for item in archive.infolist()) <= MAX_ARCHIVE,
                "expanded payload exceeds budget")
        body = archive.read("manifest.json")
        meta = json.loads(body.decode("utf-8"))
        require(isinstance(meta, dict) and path.name == filename(meta.get("version"), target),
                "archive name or version mismatch")
        files = {name: archive.read(name) for name in names if name != "manifest.json"}
    # Exact canonical bytes also reject duplicate fields, extra attributes,
    # incorrect value types and a mismatch between the index and the payload.
    rebuilt = manifest(files, target, meta["version"], meta.get("commit"), meta.get("clean"))
    require(body == canonical(rebuilt), "manifest differs from payload")
    if version is not None:
        require(rebuilt["version"] == version, "version differs from source")
    if commit is not None:
        require(rebuilt["clean"] and rebuilt["commit"] == commit, "dirty or unexpected source tree")
    files["manifest.json"] = body
    return rebuilt, files


def install(files, destination, target):
    """Materialize only previously verified bytes inside a fresh private test root."""
    layout((name for name in files if name != "manifest.json"), target)
    programs = executables(target)
    destination.mkdir(mode=0o700)
    for name, data in files.items():
        path = destination / name
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        with path.open("xb") as output:
            output.write(data)
        path.chmod(0o700 if name in programs else 0o600)
