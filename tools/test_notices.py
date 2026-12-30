"""Run with python3 -I -B tools/test_notices.py. No package cache required."""

import hashlib
import importlib.util
import io
import json
import os
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("notices", ROOT / "tools/notices.py")
notices = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(notices)
MIT = (ROOT / "LICENSE").read_text(encoding="utf-8")


class Notices(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.cache = self.root / "registry/cache/example"
        self.cache.mkdir(parents=True)

    def crate(self, files):
        """Synthesize a locked archive. Never extract a test member to disk."""
        source = self.cache / "example-1.2.3.crate"
        metadata = b'[package]\nname="example"\nversion="1.2.3"\nlicense="MIT"\n'
        with tarfile.open(source, "w:gz") as archive:
            for name, data in [("Cargo.toml", metadata), *files]:
                member = tarfile.TarInfo("example-1.2.3/" + name)
                if data is None:
                    member.type = tarfile.SYMTYPE
                    member.linkname = "Cargo.toml"
                    archive.addfile(member)
                else:
                    member.size = len(data)
                    archive.addfile(member, io.BytesIO(data))
        return self.cache.parent, "example", "1.2.3", hashlib.sha256(source.read_bytes()).hexdigest()

    def test_archive_bytes_are_checked_before_parsing(self):
        args = self.crate([("LICENSE", MIT.encode())])
        path = self.cache / "example-1.2.3.crate"
        path.write_bytes(b"untrusted")
        with self.assertRaisesRegex(notices.Invalid, "checksum mismatch"):
            notices.rust_archive(*args)
        path.unlink()
        with self.assertRaisesRegex(notices.Invalid, "missing"):
            notices.rust_archive(*args)

    def test_missing_and_empty_attribution_fails_closed(self):
        with self.assertRaisesRegex(notices.Invalid, "missing attribution"):
            notices.supplement(notices.rust_archive(*self.crate([])), {})
        with self.assertRaisesRegex(notices.Invalid, "missing license terms"):
            notices.check_terms(notices.rust_archive(*self.crate([("NOTICE", b"MIT")])))
        for data in [b"", b" \n\t", b"bad\x00", b"\x1b[33m"]:
            with self.subTest(data=data), self.assertRaises(notices.Invalid):
                notices.rust_archive(*self.crate([("LICENSE", data)]))

    def test_no_archive_traversal_links_or_duplicate_documents(self):
        for entries in [[("../LICENSE", b"secret")], [("LICENSE", None)],
                        [("LICENSE", b"first"), ("LICENSE", b"second")]]:
            with self.subTest(entries=entries), self.assertRaises(notices.Invalid):
                notices.rust_archive(*self.crate(entries))

    def test_nested_notices_are_preserved_and_texts_are_deduplicated(self):
        args = self.crate([("LICENSES/MIT.txt", MIT.encode()), ("vendor/NOTICE", b"public notice")])
        item = notices.rust_archive(*args)
        notices.check_terms(item)
        other = notices.Package("second", "1.0.0", "MIT", {"COPYING": MIT})
        sdk = notices.webview(ROOT, {("webview2-com-sys", "0.39.1"): notices.WEBVIEW_CRATE})
        one = {item.key: item, other.key: other}
        report = notices.render(one, {}, sdk)
        self.assertEqual(report, notices.render(dict(reversed(one.items())), {}, sdk))
        self.assertEqual(report.count(MIT.encode()), 1)
        self.assertIn(b"vendor/NOTICE", report)
        self.assertIn(b"public notice", report)
        self.assertNotIn(str(self.root).encode(), report)
        with patch.object(notices, "MAX_OUTPUT", 8), self.assertRaises(notices.Invalid):
            notices.render(one, {}, sdk)

    def test_compound_terms_and_exceptions_are_not_flattened(self):
        for expression in ["Apache-2.0 WITH LLVM-exception OR MIT", "BSD-3-Clause AND MIT",
                           "(MIT OR Apache-2.0) AND Unicode-3.0", "MIT AND unknown"]:
            item = notices.Package("example", "1.0.0", expression, {"LICENSE": MIT})
            with self.subTest(expression=expression), self.assertRaises(notices.Invalid):
                notices.check_terms(item)
        changed = notices.Package("dunce", "1.0.6", "Apache-2.0", {})
        with self.assertRaises(notices.Invalid):
            notices.supplement(changed, {})

    def test_unknown_registry_and_conflicting_locks_are_rejected(self):
        path = self.root / "apps/desktop/src-tauri"
        path.mkdir(parents=True)
        entry = (
            'version=4\n[[package]]\nname="abc"\nversion="1.0.0"\n'
            'source="{}"\nchecksum="{}"\n'
        )
        (self.root / "Cargo.lock").write_text(entry.format(notices.REGISTRY, "a" * 64))
        for source in ["git+https://example.invalid/repo", notices.REGISTRY]:
            (path / "Cargo.lock").write_text(entry.format(source, "b" * 64))
            with self.subTest(source=source), self.assertRaises(notices.Invalid):
                notices.locked(self.root)

    def test_sdk_bytes_and_loader_identity_are_pinned(self):
        crate = ("webview2-com-sys", "0.39.1")
        with self.assertRaises(notices.Invalid):
            notices.webview(ROOT, {crate: "different"})
        sdk = self.root / "tools/webview2"
        sdk.mkdir(parents=True)
        (sdk / "LICENSE.txt").write_bytes(b"wrong document")
        with self.assertRaisesRegex(notices.Invalid, "attribution changed"):
            notices.webview(self.root, {crate: notices.WEBVIEW_CRATE})

    def test_output_and_prior_contents_survive_failure(self):
        output = self.root / "notices.txt"
        with patch.object(notices.os, "fsync", side_effect=OSError), self.assertRaises(OSError):
            notices.publish(output, b"first")
        self.assertFalse(output.exists())
        notices.publish(output, b"published")
        with self.assertRaises(FileExistsError):
            notices.publish(output, b"replacement")
        self.assertEqual(output.read_bytes(), b"published")
        self.assertEqual({p.name for p in self.root.iterdir()}, {"registry", "notices.txt"})

    def test_frozen_install_is_required(self):
        store = self.root / "node_modules/.pnpm"
        store.mkdir(parents=True)
        (store / "lock.yaml").write_text("old")
        (self.root / "pnpm-lock.yaml").write_text("new")
        with self.assertRaisesRegex(notices.Invalid, "installed pnpm lock"):
            notices.frontend(self.root)

    @unittest.skipUnless(os.name == "posix", "requires unprivileged directory symlinks")
    def test_javascript_uses_installed_peer_graph_and_pins_consumed_texts(self):
        modules = self.root / "node_modules"
        store = modules / ".pnpm"
        store.mkdir(parents=True)
        (store / "lock.yaml").write_bytes(b"reviewed")
        (self.root / "pnpm-lock.yaml").write_bytes(b"reviewed")
        app = {"dependencies": {"ui": "1.0.0"}, "devDependencies": {"vite": "1.0.0"}}
        (self.root / "package.json").write_text(json.dumps(app))
        proof = {}
        for name, parent in [("ui", modules), ("peer", store / "ui/node_modules"),
                             ("vite", modules), ("rolldown", store / "vite/node_modules")]:
            package = store / name / "node_modules" / name
            package.mkdir(parents=True)
            (parent / name).symlink_to(package, target_is_directory=True)
            info = {"name": name, "version": "1.0.0", "license": "MIT"}
            if name == "ui":
                info["peerDependencies"] = {"peer": "1.0.0"}
            data = json.dumps(info).encode()
            (package / "package.json").write_bytes(data)
            (package / "LICENSE").write_bytes(MIT.encode())
            proof[name + "@1.0.0"] = [hashlib.sha256(data).hexdigest(), {"LICENSE": MIT}]
        roots = {"ui": "1.0.0", "vite": "1.0.0"}
        canonical = json.dumps([roots, proof], sort_keys=True, separators=(",", ":")).encode()
        expected = hashlib.sha256(b"reviewed\0" + canonical).hexdigest()
        with patch.object(notices, "FRONTEND_SHA256", expected):
            self.assertEqual(set(notices.frontend(self.root)), set(proof))
            (store / "peer/node_modules/peer/LICENSE").write_bytes(b"replaced")
            with self.assertRaisesRegex(notices.Invalid, "review changed pnpm"):
                notices.frontend(self.root)
            (modules / "ui").unlink()
            (modules / "ui").symlink_to(self.root, target_is_directory=True)
            with self.assertRaisesRegex(notices.Invalid, "outside virtual store"):
                notices.frontend(self.root)


if __name__ == "__main__":
    unittest.main()
