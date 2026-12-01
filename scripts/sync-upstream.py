"""Prepare an upstream merge for validation, or publish a validated commit.

Preparation only writes a dedicated candidate branch. Publication never force
pushes main, and refuses to publish if main advanced during validation.
"""
import argparse
import json
import os
import re
import subprocess
import urllib.error
import urllib.request


class GitHub:
    def __init__(self, repository):
        if not re.fullmatch(r"[\w.-]+/[\w.-]+", repository):
            raise ValueError("Invalid GitHub repository")
        self.url = "https://api.github.com/repos/" + repository
        self.token = os.environ["GH_TOKEN"]

    def request(self, method, path, data):
        request = urllib.request.Request(self.url + path, method=method, data=json.dumps(data).encode(), headers={
            "Authorization": "Bearer " + self.token, "Accept": "application/vnd.github+json",
            "Content-Type": "application/json", "X-GitHub-Api-Version": "2022-11-28",
        })
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                body = response.read()
                return response.status, json.loads(body) if body else {}
        except urllib.error.HTTPError as error:
            if error.code == 409 and path == "/merges":
                return 409, {}
            raise RuntimeError(f"GitHub {method} {path}: HTTP {error.code}: {error.read().decode()}") from None


def server_merge(api, base, upstream, candidate):
    # Merge existing commits through GitHub's branch API rather than authoring
    # workflow-file changes over a GITHUB_TOKEN Git push. No PAT is stored.
    # Starting at upstream also leaves a useful review head if merging conflicts.
    api.request("POST", "/git/refs", {"ref": "refs/heads/" + candidate, "sha": upstream})
    status, response = api.request("POST", "/merges", {"base": candidate, "head": base, "commit_message": f"Merge fork customizations with upstream {upstream}"})
    if status == 409:
        return False, upstream
    if status not in (200, 201) or not response.get("sha"):
        raise RuntimeError(f"Unexpected GitHub merge response: {status}")
    return True, response["sha"]


def git(*args, check=True):
    result = subprocess.run(["git", *args], text=True, capture_output=True, encoding="utf-8")
    if check and result.returncode:
        raise RuntimeError(result.stderr.strip() or result.stdout.strip())
    return result


def ancestor(older, newer):
    return git("merge-base", "--is-ancestor", older, newer, check=False).returncode == 0


def outputs(values, output):
    if output:
        with open(output, "a", encoding="utf-8") as stream:
            for key, value in values.items():
                stream.write(f"{key}={str(value).lower() if isinstance(value, bool) else value}\n")
    print(json.dumps(values, ensure_ascii=False))
    return values


def prepare(upstream, branch="main", output=None, api=None):
    if git("status", "--porcelain", "--untracked-files=no").stdout.strip():
        raise RuntimeError("Refusing to merge with tracked working-tree changes")
    base = git("rev-parse", "HEAD").stdout.strip()
    git("fetch", "--no-tags", upstream, f"{branch}:refs/remotes/sync-upstream/main")
    upstream_sha = git("rev-parse", "refs/remotes/sync-upstream/main").stdout.strip()
    if ancestor(upstream_sha, base):
        return outputs({"changed": False, "clean": False, "base": base, "upstream": upstream_sha, "sha": "", "branch": ""}, output)
    candidate = f"automation/upstream-{upstream_sha[:12]}-{base[:12]}"
    existing = git("ls-remote", "--heads", "origin", f"refs/heads/{candidate}").stdout.strip()
    if existing:
        # A maintainer may have resolved an earlier conflict on this branch.
        # Never overwrite those changes, even if they are not yet mergeable.
        git("fetch", "origin", f"refs/heads/{candidate}:refs/remotes/sync-candidate/main")
        sha = git("rev-parse", "refs/remotes/sync-candidate/main").stdout.strip()
        clean = ancestor(base, sha) and ancestor(upstream_sha, sha)
    elif api:
        clean, sha = server_merge(api, base, upstream_sha, candidate)
    else:
        merge = git("-c", "user.name=github-actions[bot]", "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com",
                    "merge", "--no-ff", "-m", f"Merge upstream main at {upstream_sha}", upstream_sha, check=False)
        clean = merge.returncode == 0
        if clean:
            sha = git("rev-parse", "HEAD").stdout.strip()
        else:
            conflicts = git("diff", "--name-only", "--diff-filter=U").stdout.strip()
            if not conflicts:
                raise RuntimeError(merge.stderr.strip() or merge.stdout.strip())
            print("Merge conflicts:\n" + conflicts)
            git("merge", "--abort")
            sha = upstream_sha
        git("push", "origin", f"{sha}:refs/heads/{candidate}")
    return outputs({"changed": True, "clean": clean, "base": base, "upstream": upstream_sha, "sha": sha, "branch": candidate}, output)


def publish(base, candidate, upstream, branch="main", api=None):
    git("fetch", "--no-tags", "origin", branch)
    current = git("rev-parse", "FETCH_HEAD").stdout.strip()
    if current != base:
        raise RuntimeError("Main advanced during validation; rerun synchronization instead of overwriting it")
    git("fetch", "origin", candidate)
    if not ancestor(base, candidate) or not ancestor(upstream, candidate):
        raise RuntimeError("Candidate must contain both the fork base and upstream commit")
    # A concurrent main update can still happen after the check: a normal push
    # rejects a non-fast-forward update. Never replace this with --force.
    if api:
        api.request("PATCH", "/git/refs/heads/" + branch, {"sha": candidate, "force": False})
    else:
        git("push", "origin", f"{candidate}:refs/heads/{branch}")
    return {"published": candidate}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    merge = commands.add_parser("prepare")
    merge.add_argument("--upstream", default="https://github.com/Lemxy/WinRust.git")
    merge.add_argument("--branch", default="main")
    merge.add_argument("--output", default=os.environ.get("GITHUB_OUTPUT"))
    merge.add_argument("--github-repository")
    push = commands.add_parser("publish")
    for name in ["base", "candidate", "upstream"]:
        push.add_argument("--" + name, required=True)
    push.add_argument("--branch", default="main")
    push.add_argument("--github-repository")
    args = parser.parse_args()
    api = GitHub(args.github_repository) if args.github_repository else None
    if args.command == "prepare":
        prepare(args.upstream, args.branch, args.output, api)
    else:
        print(json.dumps(publish(args.base, args.candidate, args.upstream, args.branch, api)))


if __name__ == "__main__":
    main()
