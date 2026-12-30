"""Release assembly and permission regressions. No network calls or build credentials."""
from copy import deepcopy
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import distribution as dist
import package
import release
from test_distribution import REVISION, VERSION, encode

DIGEST = "2" * 64


class Candidate(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.native = self.root / "native"
        self.output = self.root / "reviewed"
        for job in release.NATIVE:
            (self.native / job).mkdir(parents=True)
            self.add(job)
        self.job = next(iter(release.NATIVE))
        self.directory = next((self.native / self.job).iterdir())

    def add(self, job, **options):
        target = release.NATIVE[job]
        data = encode(target, **options)
        digest = dist.sha(data)
        package.save(self.native / job / digest, dist.filename(VERSION, target), data, digest)

    def assemble(self):
        return release.assemble(self.native, self.output, VERSION, REVISION)

    def test_all_native_packages_and_exact_checksums(self):
        digest = self.assemble()
        expected = [f"{dist.sha(encode(t))}  {dist.filename(VERSION, t)}\n"
                    for t in release.NATIVE.values()]
        self.assertEqual((self.output / "SHA256SUMS").read_bytes(),
                         "".join(sorted(expected, key=lambda line: line[66:])).encode())
        release.check(self.output, digest, VERSION, REVISION)
        with self.assertRaises(FileExistsError):
            self.assemble()
        with self.assertRaisesRegex(ValueError, "aggregate"):
            release.check(self.output, "e" * 64, VERSION, REVISION)
        with self.assertRaisesRegex(ValueError, "source"):
            release.check(self.output, digest, VERSION, "d" * 40)

    def test_refuses_a_second_result_even_when_each_digest_matches(self):
        self.add(self.job, commit="b" * 40)
        with self.assertRaisesRegex(ValueError, "one native"):
            self.assemble()

    def test_missing_job(self):
        (self.native / self.job).rename(self.root / "unavailable")
        with self.assertRaisesRegex(ValueError, "native jobs"):
            self.assemble()

    def test_mixed_source_versions_and_dirty_builds(self):
        self.directory.rename(self.root / "old")
        self.add(self.job, clean=False)
        with self.assertRaisesRegex(ValueError, "dirty"):
            self.assemble()

    def test_swapped_targets(self):
        second = list(release.NATIVE)[1]
        (self.native / self.job).rename(self.root / "temp")
        (self.native / second).rename(self.native / self.job)
        (self.root / "temp").rename(self.native / second)
        with self.assertRaisesRegex(ValueError, "unexpected native"):
            self.assemble()

    def test_mutated_sidecar(self):
        next(self.directory.glob("*.sha256")).write_bytes(b"old\n")
        with self.assertRaisesRegex(ValueError, "checksum file"):
            self.assemble()

    def test_mutated_candidate_and_extra_payload(self):
        digest = self.assemble()
        next(self.output.glob("*.zip")).write_bytes(b"tampered")
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            release.check(self.output, digest, VERSION, REVISION)
        (self.output / "other").mkdir()
        with self.assertRaisesRegex(ValueError, "extra artifacts"):
            release.check(self.output, digest, VERSION, REVISION)


class Publication(unittest.TestCase):
    def setUp(self):
        self.env = {
            "GITHUB_REPOSITORY": release.REPO,
            "GITHUB_REF": "refs/heads/main", "GITHUB_EVENT_NAME": "workflow_dispatch",
            "GITHUB_SHA": REVISION, "EXPECTED_SHA": REVISION, "RELEASE_SHA": REVISION,
            "STABLE_SHA": REVISION, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "123",
            "RELEASE_TAG": "v" + VERSION, "GITHUB_ACTOR": "author",
            "GITHUB_TRIGGERING_ACTOR": "author",
        }
        self.environment = {
            "id": 10, "name": "release",
            "protection_rules": [{"type": "required_reviewers", "prevent_self_review": True,
                                  "reviewers": [{"type": "User", "reviewer": {"id": 2}}]}],
        }
        self.comment = release.approval(VERSION, REVISION, DIGEST)
        self.approval = {
            "user": {"id": 2, "login": "reader", "type": "User"}, "state": "approved",
            "environments": [{"id": 10, "name": "release"}], "comment": self.comment,
        }

    def test_no_implicit_publishing_or_prerelease_promotion(self):
        release.context(self.env, VERSION, REVISION)
        for field, value in {"GITHUB_REPOSITORY": "other/Superquinch", "GITHUB_REF": "refs/heads/test",
                             "GITHUB_EVENT_NAME": "push", "GITHUB_RUN_ATTEMPT": "2",
                             "GITHUB_SHA": "b" * 40, "EXPECTED_SHA": "", "RELEASE_SHA": "",
                             "RELEASE_TAG": "v1.20.2", "STABLE_SHA": ""}.items():
            with self.subTest(field=field), self.assertRaises(ValueError):
                release.context({**self.env, field: value}, VERSION, REVISION)
        prerelease = {**self.env, "STABLE_SHA": "", "RELEASE_TAG": "v0.1.0"}
        release.context(prerelease, "0.1.0", REVISION)

    def test_environment_cannot_be_implicit_or_self_reviewed(self):
        self.assertEqual(release.reviewers(self.environment), {2})
        for change in ({"prevent_self_review": False}, {"type": "wait_timer"}, {"reviewers": []},
                       {"reviewers": [{"type": "Team", "reviewer": {"id": 2}}]}):
            environment = deepcopy(self.environment)
            environment["protection_rules"][0].update(change)
            with self.assertRaises(ValueError):
                release.reviewers(environment)

    def test_review_must_name_exact_artifacts_and_come_from_independent_reviewer(self):
        release.approved(self.environment, [self.approval], self.env, self.comment)
        for change in ({"state": "rejected"}, {"comment": "go"}, {"comment": self.comment[:-1]},
                       {"environments": [{"id": 9, "name": "release"}]},
                       {"user": {"id": 7, "login": "reader", "type": "User"}},
                       {"user": {"id": 2, "login": "Author", "type": "User"}}):
            with self.assertRaises(ValueError):
                release.approved(self.environment, [{**self.approval, **change}],
                                 self.env, self.comment)
        for history in ([], [self.approval, self.approval]):
            with self.assertRaises(ValueError):
                release.approved(self.environment, history, self.env, self.comment)

    def test_preflight_and_recorded_approval_recheck_tag_identity(self):
        tag = self.env["RELEASE_TAG"]
        ref = f"refs/tags/{tag}"
        tag_object = "9" * 40
        data = {
            "git/ref/tags/" + tag: {"ref": ref, "object": {"sha": tag_object}},
            "environments/release": self.environment,
            "actions/runs/123/approvals": [self.approval],
        }
        with tempfile.TemporaryDirectory() as tmp, patch.object(package, "ROOT", Path(tmp)), \
                patch.object(release, "github", side_effect=data.__getitem__) as api, \
                patch.object(package, "git") as git:
            notes = Path(tmp) / "CHANGELOG.md"
            notes.write_text(f"## {VERSION} · Unreleased\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "changelog"):
                release.authorize(self.env, VERSION, REVISION, None)
            api.assert_not_called()
            notes.write_text(f"## {VERSION} · 2026-12-30\n", encoding="utf-8")
            git.side_effect = lambda *args: REVISION if args[-1] == ref + "^{commit}" else tag_object
            release.authorize(self.env, VERSION, REVISION, None)
            release.authorize(self.env, VERSION, REVISION, DIGEST)
            with self.assertRaisesRegex(ValueError, "independent approval"):
                release.authorize(self.env, VERSION, REVISION, "e" * 64)
            data["git/ref/tags/" + tag]["object"]["sha"] = "d" * 40
            with self.assertRaisesRegex(ValueError, "remote tag"):
                release.authorize(self.env, VERSION, REVISION, DIGEST)
            git.side_effect = None
            git.return_value = "1" * 40
            with self.assertRaisesRegex(ValueError, "tag does not select"):
                release.authorize(self.env, VERSION, REVISION, None)


if __name__ == "__main__":
    unittest.main()
