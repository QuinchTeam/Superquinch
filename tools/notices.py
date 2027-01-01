"""Offline third-party notice bundle for the locked CLI and desktop builds."""

import argparse
import hashlib
import io
import json
import os
import re
import stat
import sys
import tarfile
import tempfile
import tomllib
from dataclasses import dataclass
from pathlib import Path, PurePosixPath


REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
MAX_TEXT = 1_000_000
MAX_OUTPUT = 10_000_000
NAME = re.compile(r"(?:@[a-z0-9_-]+/)?[a-zA-Z0-9_][a-zA-Z0-9_.-]*")
VERSION = re.compile(r"\d+\.\d+\.\d+(?:[-+][a-zA-Z0-9_.+-]+)?")
NOTICE = re.compile(
    r"(?:licen[sc]es?|copying|copyright|notices?|third[-_]party|patents|authors|unlicense)"
    r"(?:[._-].*)?", re.IGNORECASE
)
# pnpm's SRI hashes describe tarballs, not the installed license documents.
# Pin the reviewed production closure, including the lock and all consumed bytes.
FRONTEND_SHA256 = "624f37cafa86a0730b5563dffc32e7d47549bd29b6da9a756976e1e64fe2cb62"


@dataclass
class Package:
    name: str
    version: str
    license: str
    texts: dict[str, str]

    @property
    def key(self):
        return f"{self.name}@{self.version}"


class Invalid(ValueError):
    """Report only fixed messages or validated public package identifiers."""


def require(condition, reason):
    if not condition:
        raise Invalid(reason)


def read(path, maximum=MAX_TEXT):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_size <= maximum,
            "expected a bounded, ordinary file")
    with path.open("rb") as source:
        content = source.read(maximum + 1)
    require(len(content) == info.st_size, "input changed during read")
    return content


def text(content):
    result = content.decode("utf-8-sig").replace("\r\n", "\n").replace("\r", "\n")
    result = result.replace("\f", "\n")  # Page separators in D-Bus COPYING.
    require(result.strip() and not re.search(r"[\x00-\x08\x0b-\x1f\x7f-\x9f]", result),
            "empty or unsafe notice text")
    return result


def is_notice(path):
    return (NOTICE.fullmatch(path.name) or "LICENSES" in path.parts) and (
        path.suffix.lower() not in {".rs", ".js", ".ts", ".py", ".c", ".h", ".html"}
    )


def package(meta, name, version, texts):
    require(meta.get("name") == name and meta.get("version") == version,
            f"package identity mismatch for {name}")
    declaration = meta.get("license")
    require(isinstance(declaration, str) and re.fullmatch(r"[a-zA-Z0-9 ()/+.-]{2,150}", declaration),
            f"missing or unsupported declaration for {name}")
    return Package(name, version, declaration, texts)


def locked(root):
    """Use the union, including alternate targets, test and build-only packages."""
    entries = {}
    for path in [root / "Cargo.lock", root / "apps/desktop/src-tauri/Cargo.lock"]:
        lock = tomllib.loads(read(path).decode())
        require(lock["version"] == 4, "unreviewed Cargo.lock format")
        for entry in lock["package"]:
            name, version = entry["name"], entry["version"]
            require(NAME.fullmatch(name) and "/" not in name and VERSION.fullmatch(version),
                    "invalid Cargo package identifier")
            if "source" not in entry:
                require(name.startswith("superquinch-") or name == "xtask",
                        f"unreviewed local package {name}")
                continue
            require(entry["source"] == REGISTRY, f"unreviewed source for {name}")
            checksum = entry["checksum"]
            require(re.fullmatch(r"[a-f0-9]{64}", checksum)
                    and entries.setdefault((name, version), checksum) == checksum,
                    f"inconsistent Cargo checksum for {name}")
    require(entries, "no Cargo dependencies")
    return entries


def rust_archive(cache, name, version, checksum):
    stem = f"{name}-{version}"
    candidates = sorted(cache.glob(f"*/{stem}.crate"))
    require(candidates, f"missing {stem}.crate, run cargo xtask setup")
    # Verify the exact bytes parsed below. Never trust the unpacked source tree.
    raw = read(candidates[0], maximum=64_000_000)
    require(hashlib.sha256(raw).hexdigest() == checksum, f"checksum mismatch for {stem}")
    texts = {}
    manifest = None
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as archive:
        for member in archive:
            path = PurePosixPath(member.name)
            require(path.parts and path.parts[0] == stem and ".." not in path.parts
                    and "\\" not in member.name, f"unsafe archive path in {stem}")
            if member.isdir():
                continue
            relative = path.relative_to(stem)
            label = relative.as_posix()
            sqlite = name == "libsqlite3-sys" and label == "sqlite3/sqlite3.c"
            if label != "Cargo.toml" and not is_notice(relative) and not sqlite:
                continue
            require(member.isreg() and (sqlite or member.size <= MAX_TEXT)
                    and label not in texts and label.isprintable(), f"invalid document in {stem}")
            with archive.extractfile(member) as item:
                data = item.read(4096 if sqlite else MAX_TEXT)
            if sqlite:
                # Keep the release version and the upstream public-domain dedication.
                start = data.index(b"** The author disclaims copyright")
                stop = data.index(b"********", start)
                release = re.search(rb"\*\* version (\d+\.\d+\.\d+)\.", data)[1].decode()
                texts[label] = (f"SQLite {release}\nhttps://www.sqlite.org/copyright.html\n"
                                + text(data[start:stop]))
            elif label == "Cargo.toml":
                require(manifest is None, f"duplicate manifest in {stem}")
                manifest = tomllib.loads(data.decode())["package"]
            else:
                texts[label] = text(data)
    require(manifest, f"missing manifest in {stem}")
    if name == "libsqlite3-sys":
        require("sqlite3/sqlite3.c" in texts, "bundled SQLite dedication missing")
    return package(manifest, name, version, texts)


def frontend(desktop):
    modules = desktop / "node_modules"
    store = (modules / ".pnpm").resolve(strict=True)
    require(store.parent == modules.resolve() and store.name == ".pnpm",
            "expected the isolated pnpm linker")
    lock = read(desktop / "pnpm-lock.yaml").replace(b"\r\n", b"\n")
    require(lock == read(store / "lock.yaml").replace(b"\r\n", b"\n"),
            "installed pnpm lock differs from the checkout")
    app = json.loads(read(desktop / "package.json"))
    require(not app.get("optionalDependencies") and not app.get("peerDependencies"),
            "review new frontend roots")
    roots = dict(app["dependencies"])
    roots["vite"] = app["devDependencies"]["vite"]
    # Vite can inject module preload code. Rolldown can inject runtime helpers.
    # Their published license bundles include the relevant nested notices.
    queue = [(modules, name, version) for name, version in roots.items()]
    packages, visited, inputs = {}, set(), {}
    while queue:
        parent, name, expected = queue.pop()
        require(NAME.fullmatch(name), "invalid npm package identifier")
        directory = (parent / name).resolve(strict=True)
        require(directory.is_relative_to(store) and directory.parts[-len(Path(name).parts):]
                == Path(name).parts, f"npm package outside virtual store for {name}")
        meta_bytes = read(directory / "package.json")
        meta = json.loads(meta_bytes)
        version = meta["version"]
        require(VERSION.fullmatch(version) and (expected is None or version == expected),
                f"unexpected npm version for {name}")
        if directory in visited:
            continue
        visited.add(directory)
        files = {f.name: text(read(f)) for f in directory.iterdir() if is_notice(f)}
        item = package(meta, name, version, files)
        proof = [hashlib.sha256(meta_bytes).hexdigest(), files]
        require(inputs.setdefault(item.key, proof) == proof, f"ambiguous npm package {name}")
        packages[item.key] = item
        peers = directory.parents[1] if name.startswith("@") else directory.parent
        require(peers.name == "node_modules", "unexpected pnpm layout")
        if name in {"vite", "rolldown"}:
            if name == "vite":
                queue.append((peers, "rolldown", None))
            continue
        for group in ("dependencies", "optionalDependencies", "peerDependencies"):
            queue.extend((peers, child, None) for child in meta.get(group, {}))
    proof = json.dumps([roots, inputs], sort_keys=True, separators=(",", ":")).encode()
    actual = hashlib.sha256(lock + b"\0" + proof).hexdigest()
    require(actual == FRONTEND_SHA256, f"review changed pnpm attribution inputs, SHA-256 {actual}")
    return packages



# These published crates omit the Apache text but explicitly offer Apache 2.0.
# No automatic fallback for new packages or versions.
APACHE = set("""
    dispatch2@0.3.1 dunce@1.0.5 jni-sys-macros@0.4.1 libappindicator-sys@0.10.0
    ndk@0.9.0 ndk-context@0.1.1 ndk-sys@0.6.0+11769913
    objc2-app-kit@0.3.2 objc2-cloud-kit@0.3.2 objc2-core-data@0.3.2
    objc2-core-foundation@0.3.2 objc2-core-graphics@0.3.2 objc2-core-image@0.3.2
    objc2-core-location@0.3.2 objc2-core-text@0.3.2 objc2-exception-helper@0.1.1
    objc2-io-surface@0.3.2 objc2-quartz-core@0.3.2 objc2-system-configuration@0.3.2
    objc2-ui-kit@0.3.2 objc2-uniform-type-identifiers@0.3.2
    objc2-user-notifications@0.3.2 objc2-web-kit@0.3.2
    winapi-i686-pc-windows-gnu@0.4.0 winapi-x86_64-pc-windows-gnu@0.4.0
""".split())

# Project labels are attributions where upstream supplied no copyright line.
# Sources and the reviewed revisions are in docs/implementation/notices.md.
DLOPEN = (
    "Copyright (c) 2017 Szymon Wieloch\n"
    "Copyright (C) 2019 Ahmed Masud <ahmed.masud@saf.ai>\n"
    "Copyright (C) 2022 OpenByte <development.openbyte@gmail.com>"
)
MIT = {
    "block2@0.6.2": "objc2 project contributors",
    "objc2@0.6.5": "objc2 project contributors",
    "objc2-encode@4.1.0": "objc2 project contributors",
    "objc2-foundation@0.3.2": "objc2 project contributors",
    "dlopen2@0.8.2": DLOPEN,
    "dlopen2_derive@0.4.3": DLOPEN,
    "webview2-com@0.39.1": "Copyright (c) 2021 Bill Avery",
    "webview2-com-macros@0.8.1": "Copyright (c) 2021 Bill Avery",
    "webview2-com-sys@0.39.1": "Copyright (c) 2021 Bill Avery",
    "locate-character@3.0.0": "Rich Harris",
    "is-reference@3.0.3": "Rich Harris",
}


def supplement(item, rust):
    """Supply only specifically reviewed gaps from verified local packages."""
    key = item.key
    if item.texts and key != "dunce@1.0.5":
        return
    if key in APACHE and "Apache-2.0" in item.license:
        item.texts["supplemental Apache-2.0"] = rust["anstyle@1.0.15"].texts["LICENSE-APACHE"]
    elif key in MIT and item.license == "MIT":
        template = rust["anstyle@1.0.15"].texts["LICENSE-MIT"]
        terms = template[template.index("Permission is hereby granted"):]
        item.texts["supplemental MIT"] = f"{MIT[key]}\n\n{terms}"
    elif key == "alloc-stdlib@0.3.0" and item.license == "BSD-3-Clause":
        item.texts["parent project LICENSE"] = rust["alloc-no-stdlib@3.0.0"].texts["LICENSE"]
    elif key == "selectors@0.41.0" and item.license == "MPL-2.0":
        item.texts["supplemental MPL-2.0"] = rust["cssparser@0.38.0"].texts["LICENSE"]
    else:
        raise Invalid(f"missing attribution for {key}")


def check_terms(item):
    # A short declaration, AUTHORS or NOTICE alone is not a license. Keep all
    # supplied alternatives and verify the compound requirements we ship.
    body = " ".join("\n".join(item.texts.values()).lower().split())
    signatures = {
        "MIT": "permission is hereby granted",
        "Apache-2.0": "apache license",
        "BSD-3-Clause": "redistribution and use in source and binary forms",
        "MPL-2.0": "mozilla public license version 2.0",
        "Unicode-3.0": "unicode license v3",
        "Zlib": "this software is provided",
        "ISC": "permission to use, copy, modify",
    }
    expression = item.license
    if " AND " in expression:
        require(expression in {"(MIT OR Apache-2.0) AND Unicode-3.0", "Apache-2.0 AND MIT",
                               "BSD-3-Clause AND MIT"}, f"review compound license for {item.key}")
    if " WITH " in expression:
        require("Apache-2.0 WITH LLVM-exception" in expression and "llvm exceptions" in body,
                f"missing license exception for {item.key}")
        expression = expression.replace("Apache-2.0 WITH LLVM-exception", "Apache-2.0")
    for part in expression.split(" AND "):
        options = re.split(r"\s+OR\s+|\s*/\s*", part.strip("()"))
        require(len(body) > 400 and any(token in signatures and signatures[token] in body
                                        for token in options),
                f"missing license terms for {item.key}")


WEBVIEW_CRATE = "b3a07132775117d6065853d9d1178157b8c90e228de47129d6bce2c7edebedfb"
WEBVIEW_TEXTS = {
    "LICENSE.txt": "0af8f1b807512aae39c2ac1aa4d0cae65cabecb6fd554b8439a5162a0d6eca55",
    "NOTICE.txt": "106423785c5b7eba0a8e61d1837f2132e9c828e20ad530f565d981c1df60dd90",
}


def webview(root, crates):
    require(crates.get(("webview2-com-sys", "0.39.1")) == WEBVIEW_CRATE,
            "review the new Microsoft SDK and loader binaries")
    texts = {}
    for filename, digest in WEBVIEW_TEXTS.items():
        raw = read(root / "tools" / "webview2" / filename)
        require(hashlib.sha256(raw).hexdigest() == digest, "Microsoft SDK attribution changed")
        texts[filename] = text(raw)
    return Package("Microsoft.Web.WebView2", "1.0.3800.47", "SDK license and notices", texts)


def render(rust, js, sdk):
    lines = [
        "THIRD-PARTY NOTICES",
        "",
        "The Cargo inventory includes both complete lockfiles, including build, test",
        "and other platform dependencies. The JavaScript inventory includes the",
        "desktop production graph, peers and build tools that supply runtime helpers.",
        "Some components or license alternatives may be unused in a given binary.",
        "The Microsoft SDK documents apply to the Windows WebView2 loader.",
        "",
        "Original sources, including MPL-2.0 source packages, are available from",
        "the package URLs below. Numbers refer to the complete texts that follow.",
        "",
    ]
    numbers = {}
    for label, items in [("Cargo", rust), ("npm", js), ("NuGet", {sdk.key: sdk})]:
        lines.append(f"===== {label} ({len(items)}) =====\n")
        for key, item in sorted(items.items()):
            if label == "Cargo":
                source = f"https://crates.io/api/v1/crates/{item.name}/{item.version}/download"
            elif label == "npm":
                leaf = item.name.split("/")[-1]
                source = f"https://registry.npmjs.org/{item.name}/-/{leaf}-{item.version}.tgz"
            else:
                source = f"https://www.nuget.org/packages/{item.name}/{item.version}"
            lines.extend([f"{key}  {item.license}", source])
            for filename, contents in sorted(item.texts.items()):
                number = numbers.setdefault(contents, len(numbers) + 1)
                lines.append(f"  [{number}] {filename}")
            lines.append("")
    for contents, number in numbers.items():
        lines.extend([f"===== [{number}] =====", contents, ""])
    result = "\n".join(lines).encode("utf-8")
    require(len(result) <= MAX_OUTPUT, "notice bundle exceeds 10 MB")
    return result


def build(root, cache):
    crates = locked(root)
    rust = {}
    for (name, version), checksum in sorted(crates.items()):
        item = rust_archive(cache, name, version, checksum)
        rust[item.key] = item
    js = frontend(root / "apps/desktop")
    for item in [*rust.values(), *js.values()]:
        supplement(item, rust)
        check_terms(item)
    return render(rust, js, webview(root, crates))


def publish(output, content):
    # Same-directory hard link publishes the complete file without replacement.
    stage = tempfile.NamedTemporaryFile(dir=output.parent, delete=False)
    try:
        with stage as stream:
            stream.write(content)
            stream.flush()
            os.fsync(stream.fileno())
        os.link(stage.name, output)
    finally:
        Path(stage.name).unlink()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True, help="new file under an existing directory")
    args = parser.parse_args()
    try:
        home = Path(os.environ["CARGO_HOME"]) if "CARGO_HOME" in os.environ else Path.home() / ".cargo"
        publish(args.output, build(Path.cwd(), home / "registry/cache"))
    except Invalid as problem:
        parser.exit(1, f"notices: {problem}\n")
    except FileExistsError:
        parser.exit(1, "notices: output already exists\n")
    except (OSError, ValueError, KeyError, TypeError, AttributeError, tarfile.TarError):
        parser.exit(1, "notices: invalid or missing inputs or output failure. Run cargo xtask setup and check the destination\n")


if __name__ == "__main__":
    main()
