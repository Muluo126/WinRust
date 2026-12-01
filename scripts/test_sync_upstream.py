"""Real local Git repositories exercise the sync workflow without any credentials."""
import importlib.util
from pathlib import Path
import os
import subprocess
import tempfile
import unittest
from unittest.mock import Mock

spec = importlib.util.spec_from_file_location("sync", Path(__file__).with_name("sync-upstream.py"))
sync = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sync)


class UpstreamSync(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.cwd = Path.cwd()
        for name in ["upstream", "fork"]:
            self.run_git(self.root, "init", "--bare", "--initial-branch=main", str(self.root / name))
        self.run_git(self.root, "clone", str(self.root / "upstream"), str(self.root / "author"))
        self.author = self.root / "author"
        self.run_git(self.author, "config", "user.name", "Fixture")
        self.run_git(self.author, "config", "user.email", "fixture@example.invalid")
        self.commit(self.author, "shared.txt", "original\n")
        self.run_git(self.author, "push", "origin", "main")
        self.run_git(self.author, "push", str(self.root / "fork"), "main")
        self.run_git(self.root, "clone", str(self.root / "fork"), str(self.root / "work"))
        self.work = self.root / "work"
        self.run_git(self.work, "config", "user.name", "Fixture")
        self.run_git(self.work, "config", "user.email", "fixture@example.invalid")
        os.chdir(self.work)

    def tearDown(self):
        os.chdir(self.cwd)
        self.temp.cleanup()

    def run_git(self, cwd, *args):
        p = subprocess.run(["git", *args], cwd=cwd, text=True, capture_output=True, encoding="utf-8")
        if p.returncode:
            self.fail(p.stderr + p.stdout)
        return p.stdout.strip()

    def commit(self, cwd, name, content):
        (cwd / name).write_text(content, encoding="utf-8")
        self.run_git(cwd, "add", name)
        self.run_git(cwd, "commit", "-m", "Fixture change")

    def update(self, conflict=False):
        self.commit(self.work, "shared.txt" if conflict else "custom.txt", "fork customization\n")
        self.run_git(self.work, "push", "origin", "main")
        self.commit(self.author, "shared.txt" if conflict else "upstream.txt", "upstream update\n")
        self.run_git(self.author, "push", "origin", "main")
        return sync.prepare(str(self.root / "upstream"))

    def remote_main(self):
        return self.run_git(self.root, "--git-dir", str(self.root / "fork"), "rev-parse", "main")

    def test_no_update_does_not_create_a_branch(self):
        before = self.remote_main()
        self.assertFalse(sync.prepare(str(self.root / "upstream"))["changed"])
        self.assertEqual(self.remote_main(), before)
        self.assertEqual(self.run_git(self.root, "--git-dir", str(self.root / "fork"), "branch", "--list", "automation/*"), "")

    def test_github_candidate_starts_from_upstream_and_keeps_main_out_of_the_api_call(self):
        api = Mock()
        api.request.side_effect = [(201, {}), (201, {"sha": "merged"})]
        self.assertEqual(sync.server_merge(api, "fork-base", "upstream-sha", "automation/fixture"), (True, "merged"))
        calls = api.request.call_args_list
        self.assertEqual(calls[0].args, ("POST", "/git/refs", {"ref": "refs/heads/automation/fixture", "sha": "upstream-sha"}))
        self.assertEqual(calls[1].args[2]["head"], "fork-base")
        self.assertEqual(calls[1].args[2]["base"], "automation/fixture")

    def test_github_conflict_keeps_the_candidate_at_upstream_for_manual_resolution(self):
        api = Mock()
        api.request.side_effect = [(201, {}), (409, {})]
        self.assertEqual(sync.server_merge(api, "fork-base", "upstream-sha", "automation/fixture"), (False, "upstream-sha"))
        self.assertEqual(api.request.call_count, 2)

    def test_github_publish_explicitly_disallows_forcing_a_reference(self):
        result = self.update()
        api = Mock()
        sync.publish(result["base"], result["sha"], result["upstream"], api=api)
        api.request.assert_called_once_with("PATCH", "/git/refs/heads/main", {"sha": result["sha"], "force": False})

    def test_clean_candidate_retains_customizations_and_only_publish_changes_main(self):
        result = self.update()
        self.assertTrue(result["clean"])
        self.assertEqual(self.remote_main(), result["base"])
        self.assertTrue((self.work / "custom.txt").is_file())
        self.assertTrue((self.work / "upstream.txt").is_file())
        sync.publish(result["base"], result["sha"], result["upstream"])
        self.assertEqual(self.remote_main(), result["sha"])

    def test_conflict_keeps_main_and_exposes_upstream_for_a_review_pr(self):
        result = self.update(conflict=True)
        self.assertFalse(result["clean"])
        self.assertEqual(self.remote_main(), result["base"])
        self.assertEqual((self.work / "shared.txt").read_text(), "fork customization\n")
        self.assertEqual(result["sha"], result["upstream"])

    def test_manual_resolution_is_reused_without_rewriting_the_candidate(self):
        result = self.update(conflict=True)
        self.run_git(self.work, "checkout", "-b", "resolved", result["upstream"])
        subprocess.run(["git", "merge", "--no-commit", result["base"]], cwd=self.work, capture_output=True)
        (self.work / "shared.txt").write_text("fork and upstream resolved\n")
        self.run_git(self.work, "add", "shared.txt")
        self.run_git(self.work, "commit", "-m", "Resolve both sides")
        resolved = self.run_git(self.work, "rev-parse", "HEAD")
        self.run_git(self.work, "push", "origin", f"HEAD:refs/heads/{result['branch']}")
        self.run_git(self.work, "checkout", "main")
        again = sync.prepare(str(self.root / "upstream"))
        self.assertTrue(again["clean"])
        self.assertEqual(again["sha"], resolved)

    def test_publish_refuses_a_main_update_that_arrived_during_validation(self):
        result = self.update()
        self.run_git(self.work, "checkout", "--detach", result["base"])
        self.commit(self.work, "later.txt", "concurrent customization\n")
        newer = self.run_git(self.work, "rev-parse", "HEAD")
        self.run_git(self.work, "push", "origin", "HEAD:main")
        with self.assertRaisesRegex(RuntimeError, "Main advanced"):
            sync.publish(result["base"], result["sha"], result["upstream"])
        self.assertEqual(self.remote_main(), newer)


if __name__ == "__main__":
    unittest.main()
