"""Exercise offline Registry preparation against synthetic, non-executable archives."""

import hashlib
import importlib.util
import io
import json
import stat
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path
from unittest.mock import patch


HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("prepare", HERE / "prepare.py")
prepare = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(prepare)
from test_distribution import encode
import distribution as dist


class Preparation(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        mock_host = patch.object(dist, "host", return_value=dist.LINUX)
        self.host = mock_host.start()
        self.addCleanup(mock_host.stop)

    def archive(self, *, manifest=None, cli=None, extra=None):
        target = self.host.return_value
        executable, _ = dist.executables(target)
        path = self.root / dist.filename("0.1.0", target)
        fixture = encode(target, version="0.1.0")
        with zipfile.ZipFile(io.BytesIO(fixture)) as original, zipfile.ZipFile(path, "w") as archive:
            for entry in original.infolist():
                body = original.read(entry)
                if entry.filename == "manifest.json" and manifest is not None:
                    body = manifest.encode()
                if entry.filename == executable and cli is not None:
                    entry = cli
                archive.writestr(entry, body)
            if extra is not None:
                archive.writestr(extra, b"unexpected")
        return path, hashlib.sha256(path.read_bytes()).hexdigest()

    def test_supported_platforms_use_root_cli_and_remain_blocked(self):
        for target, platform, executable in (
            (dist.LINUX, "linux-x86_64", "superquinch"),
            (dist.MAC, "darwin-aarch64", "superquinch"),
            (dist.WINDOWS, "windows-x86_64", "superquinch.exe"),
        ):
            with self.subTest(target=target):
                self.host.return_value = target
                path, digest = self.archive()
                report = prepare.prepare(path, digest)
                self.assertEqual(report["eligibility"]["status"], "blocked")
                self.assertFalse(report["eligibility"]["submission_allowed"])
                self.assertEqual(report["candidate"]["distribution"], {"binary": {
                    platform: {
                        "archive": f"https://example.invalid/releases/download/v0.1.0/{path.name}",
                        "sha256": digest,
                        "cmd": f"./{executable}",
                        "args": ["acp", "--profile", "dev", "--repository", "demo"],
                    },
                }})

    def test_independent_digest_catches_tampering(self):
        path, expected = self.archive()
        path.write_bytes(path.read_bytes() + b"tamper")
        path.with_suffix(".zip.sha256").write_text(hashlib.sha256(path.read_bytes()).hexdigest())
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            prepare.package(path, expected)

    def test_cli_requires_digest_and_has_no_submission_mode(self):
        path, digest = self.archive()
        for options in ([], ["--sha256", digest, "--submit"]):
            result = subprocess.run(
                [sys.executable, "-I", "-B", str(HERE / "prepare.py"), str(path), *options],
                timeout=10, capture_output=True, check=False,
            )
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, b"")

    def test_rejects_wrong_target_version_and_duplicate_keys(self):
        target = dist.LINUX
        for manifest in (
            '{"target":"unknown","version":"0.1.0"}',
            json.dumps({"target": target, "version": "0.1.0-preview.1"}),
            json.dumps({"target": target, "version": "0.2.0"}),
            '{"version":"0.1.0","version":"0.1.0","target":"' + target + '"}',
        ):
            with self.subTest(manifest=manifest), self.assertRaises(ValueError):
                prepare.package(*self.archive(manifest=manifest))

    def test_rejects_missing_ambiguous_and_unsafe_members(self):
        link = zipfile.ZipInfo("superquinch")
        link.external_attr = (stat.S_IFLNK | 0o777) << 16
        for options in (
            {"cli": "bin/superquinch"}, {"cli": link}, {"extra": "SUPERQUINCH"},
            {"extra": "../escape"}, {"extra": "/absolute"}, {"extra": "docs:evil"},
        ):
            with self.subTest(options=options), self.assertRaises(ValueError):
                prepare.package(*self.archive(**options))

    def test_official_schema_checks_license_url_and_target_fields(self):
        entry = prepare.package(*self.archive())
        invalid = entry.copy()
        del invalid["license_url"]
        with self.assertRaisesRegex(ValueError, "Invalid Registry entry"):
            prepare.validate(invalid)
        entry["distribution"]["binary"]["linux-x86_64"]["sha256"] = "truncated"
        with self.assertRaisesRegex(ValueError, "Invalid Registry entry"):
            prepare.validate(entry)

    def test_icon_uses_only_reviewed_monochrome_svg(self):
        svg = ET.parse(HERE / "icon.svg").getroot()
        ns = "{http://www.w3.org/2000/svg}"
        self.assertEqual(svg.tag, ns + "svg")
        self.assertEqual(svg.attrib, {"width": "16", "height": "16", "viewBox": "0 0 16 16"})
        self.assertEqual([node.tag for node in svg], [ns + "path"])
        self.assertEqual(svg[0].get("stroke"), "currentColor")
        self.assertEqual(svg[0].get("fill"), "none")
        self.assertEqual(set(svg[0].attrib), {"d", "fill", "stroke", "stroke-width", "stroke-linecap"})
        with patch.object(prepare, "ICON_SHA256", "changed"):
            with self.assertRaisesRegex(ValueError, "unreviewed Registry icon"):
                prepare.validate({})


if __name__ == "__main__":
    unittest.main()
