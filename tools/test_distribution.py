"""Offline format checks. Tiny synthetic headers stand in for native programs."""
import io
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

TOOLS = Path(__file__).resolve().parent
sys.path.insert(0, str(TOOLS))
import distribution as dist
import package


VERSION = "1.20.3"
REVISION = "a" * 40
HEADERS = {
    dist.LINUX: b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\x00",
    dist.MAC: b"\xcf\xfa\xed\xfe\x0c\x00\x00\x01",
    dist.WINDOWS: b"MZ" + bytes(58) + (64).to_bytes(4, "little") + b"PE\0\0\x64\x86",
}


def fixture(target):
    files = dict.fromkeys(dist.DOCUMENTS, b"test text\n")
    files["docs/implementation/recovery.md"] = b"recovery\n"
    files.update(dict.fromkeys(dist.executables(target), HEADERS[target]))
    return files


def encode(target=dist.LINUX, *, version=VERSION, commit=REVISION, clean=True):
    return dist.encode(fixture(target), target, version, commit, clean)


def alter(change):
    stream = io.BytesIO()
    with zipfile.ZipFile(io.BytesIO(encode())) as original, zipfile.ZipFile(stream, "w") as new:
        for info in original.infolist():
            data = original.read(info)
            new.writestr(info, change(info, data))
    return stream.getvalue()


class Distribution(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()

    def check(self, data, target=dist.LINUX, *, expected=None, **constraints):
        path = self.root / dist.filename(VERSION, target)
        path.write_bytes(data)
        return dist.verify(path, expected or dist.sha(data), target, **constraints)

    def test_all_platforms_are_deterministic(self):
        for target in HEADERS:
            with self.subTest(target=target):
                data = encode(target)
                files = fixture(target)
                self.assertEqual(data, dist.encode(dict(reversed(list(files.items()))), target,
                                                   VERSION, REVISION, True))
                meta, payload = self.check(data, target, version=VERSION, commit=REVISION)
                self.assertEqual(meta["target"], target)
                self.assertEqual(payload.pop("manifest.json"), dist.canonical(meta))
                self.assertEqual(payload, files)
                program = dist.executables(target)[0]
                with zipfile.ZipFile(io.BytesIO(data)) as archive:
                    self.assertEqual(archive.getinfo(program).external_attr >> 16, stat.S_IFREG | 0o755)

    def test_wrong_architecture(self):
        for target in HEADERS:
            files = fixture(target)
            files[dist.executables(target)[0]] = next(v for k, v in HEADERS.items() if k != target)
            with self.assertRaisesRegex(ValueError, "architecture"):
                dist.encode(files, target, VERSION, REVISION, True)

    def test_missing_and_ambiguous_members(self):
        files = fixture(dist.LINUX)
        for name in files:
            with self.assertRaises(ValueError):
                dist.layout(set(files) - {name}, dist.LINUX)
        for extra in ("../x.md", "/docs/x.md", "docs/../x.md", "docs/.x.md", "docs/./x.md",
                      "docs\\x.md", "docs/-/aux.md", "docs/Lpt1/x.md", "docs/NUL.md",
                      "docs/C:/x.md", "docs//x.md", "docs/pre.md/x.md", "docs/%2e%2e/y.md",
                      "docs/implementation/Recovery.md", "README.md", "config.json", "test.exe"):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                dist.layout([*files, extra], dist.LINUX)

    def test_untrusted_digest_fails_before_parsing(self):
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            self.check(b"not a zip", expected="f" * 64)
        path = self.root / dist.filename(VERSION, dist.LINUX)
        path.write_bytes(encode())
        for args in ([], ["--sha256", "b" * 64], ["--sha256", dist.sha(path.read_bytes()),
                                               "--commit", "d" * 40]):
            result = subprocess.run([sys.executable, "-I", "-B", str(TOOLS / "verify_package.py"),
                                     str(path), *args], capture_output=True, timeout=10)
            self.assertNotEqual(result.returncode, 0)
            self.assertNotIn(b"Traceback", result.stderr)

    def test_version_and_source_must_match(self):
        for version in ["v1.2.3", "01.1.1", "1.0.0-dev", "0.0.1/evil", "2..2"]:
            with self.assertRaises(ValueError):
                encode(version=version)
        with self.assertRaisesRegex(ValueError, "version"):
            self.check(encode(), version="0.1.1")
        with self.assertRaisesRegex(ValueError, "dirty"):
            self.check(encode(clean=False), commit=REVISION)
        with self.assertRaisesRegex(ValueError, "unexpected"):
            self.check(encode(), commit="f" * 40)
        self.assertFalse(self.check(encode(clean=False))[0]["clean"])
        self.assertRegex(package.version(), dist.VERSION)
        with patch.object(package, "source", return_value=(REVISION, False)), \
                patch.dict(package.os.environ, SUPERQUINCH_PACKAGE_COMMIT=REVISION):
            with self.assertRaisesRegex(ValueError, "clean revision"):
                package.build()

    def test_temporary_install_does_not_create_an_archive(self):
        files = fixture(dist.LINUX)
        with patch.object(dist, "host", return_value=dist.LINUX), \
                patch.object(package, "version", return_value=VERSION), \
                patch.object(package, "source", return_value=(REVISION, True)), \
                patch.dict(package.os.environ, SUPERQUINCH_PACKAGE_COMMIT=REVISION), \
                patch.object(package, "inputs", return_value=files), \
                patch.object(package, "exercise") as exercise, \
                patch.object(dist, "encode", side_effect=AssertionError("unexpected ZIP")), \
                patch.object(package, "save", side_effect=AssertionError("unexpected output")), \
                patch("builtins.print"):
            package.build(test_install=True)
            exercise.assert_called_once_with(files, dist.LINUX, VERSION)

    def test_mismatched_versions_stop_the_builder(self):
        with patch.object(package, "ROOT", self.root):
            shell = self.root / "apps/desktop/src-tauri"
            shell.mkdir(parents=True)
            (self.root / "Cargo.toml").write_text('[workspace.package]\nversion="0.1.1"\nlicense="MIT"')
            (shell / "Cargo.toml").write_text('[package]\nversion="0.1.1"\nlicense="MIT"')
            (shell.parent / "package.json").write_text('{"version": "0.1.0"}')
            with self.assertRaisesRegex(ValueError, "versions differ"):
                package.version()

    def test_manifest_must_be_exact(self):
        for name, changed in [("LICENSE", b"tampered"), ("manifest.json", b"{}")]:
            edited = alter(lambda i, data: changed if i.filename == name else data)
            with self.assertRaises(ValueError):
                self.check(edited)
        # A duplicate key would silently pass a normal dict comparison.
        data = alter(lambda i, d: d.replace(b'{"clean":', b'{"clean":true,"clean":')
                     if i.filename == "manifest.json" else d)
        with self.assertRaisesRegex(ValueError, "manifest"):
            self.check(data)

    def test_refuses_symlink_and_extraction_overrides(self):
        for key, value in [("external_attr", (stat.S_IFLNK | 0o755) << 16),
                           ("external_attr", (stat.S_IFREG | 0o777) << 16),
                           ("extra", b"\x34\x12\0\0"), ("comment", b"note")]:
            def change(info, data):
                if info.filename == "LICENSE":
                    setattr(info, key, value)
                return data

            with self.subTest(key=key, value=value), self.assertRaises(ValueError):
                self.check(alter(change))

    def test_size_limits(self):
        big = alter(lambda i, d: b"a" * (1024 * 1024 + 1) if i.filename == "README.md" else d)
        with self.assertRaisesRegex(ValueError, "size"):
            self.check(big)
        with patch.object(dist, "MAX_ARCHIVE", 10), self.assertRaises(ValueError):
            self.check(encode())
        with patch.object(dist, "MAX_FILES", 3), self.assertRaises(ValueError):
            self.check(encode())

    def test_retries_never_overwrite_a_different_file(self):
        data = encode()
        digest = dist.sha(data)
        name = dist.filename(VERSION, dist.LINUX)
        directory = self.root / digest
        for _ in range(2):
            package.save(directory, name, data, digest)
        sums = directory / (name + ".sha256")
        self.assertEqual(sums.read_bytes(), f"{digest}  {name}\n".encode())
        sums.write_bytes(b"old")
        with self.assertRaises(ValueError):
            package.save(directory, name, data, digest)
        self.assertEqual(sums.read_bytes(), b"old")

    @unittest.skipUnless(sys.platform in ("linux", "darwin"), "requires unprivileged symlinks")
    def test_redirected_input_and_output_parents_are_rejected_before_creation(self):
        external = self.root / "other"
        external.mkdir()
        (self.root / "target").symlink_to(external, target_is_directory=True)
        (external / "release").mkdir()
        (external / "release/superquinch").write_bytes(b"old")
        with patch.object(package, "ROOT", self.root):
            with self.assertRaisesRegex(ValueError, "redirected"):
                package.local_file("target/release/superquinch", 512)
            with self.assertRaisesRegex(ValueError, "redirected"):
                package.output_directory(self.root / "target/packages")
        self.assertFalse((external / "packages").exists())

    def test_install_requires_fresh_destination(self):
        _, files = self.check(encode())
        path = self.root / "version"
        dist.install(files, path, dist.LINUX)
        (path / "README.md").write_bytes(b"mine")
        with self.assertRaises(FileExistsError):
            dist.install(files, path, dist.LINUX)
        self.assertEqual((path / "README.md").read_bytes(), b"mine")


if __name__ == "__main__":
    unittest.main()
