#!/usr/bin/env python3
"""Allow a release only from a code owner of this workflow, on the default branch.

Reads .github/CODEOWNERS (last matching pattern wins) and the version typed into
the workflow dispatch form. Prints version and tag to GITHUB_OUTPUT.
"""

import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request

VERSION_RE = re.compile(
    r"^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$"
)
WORKFLOW_PATH = ".github/workflows/release.yml"


def split_codeowners(line):
    parts = []
    buf = []
    i = 0
    while i < len(line):
        ch = line[i]
        if ch == "\\" and i + 1 < len(line):
            buf.append(line[i + 1])
            i += 2
            continue
        if ch == "#" and not buf and parts:
            break
        if ch.isspace():
            if buf:
                parts.append("".join(buf))
                buf = []
            i += 1
            continue
        buf.append(ch)
        i += 1
    if buf:
        parts.append("".join(buf))
    return parts


def parse_rules(text):
    rules = []
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = split_codeowners(line)
        if len(parts) < 2:
            continue
        owners = [part for part in parts[1:] if part.startswith("@") and len(part) > 1]
        if owners:
            rules.append((parts[0], owners))
    return rules


def glob_body(pattern):
    out = []
    i = 0
    while i < len(pattern):
        if pattern.startswith("**/", i):
            out.append("(?:.*/)?")
            i += 3
            continue
        if pattern.startswith("**", i):
            out.append(".*")
            i += 2
            continue
        ch = pattern[i]
        if ch == "*":
            out.append("[^/]*")
        elif ch == "?":
            out.append("[^/]")
        else:
            out.append(re.escape(ch))
        i += 1
    return "".join(out)


def matches(pattern, path):
    path = path.strip().lstrip("/")
    directory = pattern.endswith("/")
    if directory:
        pattern = pattern[:-1]
    anchored = pattern.startswith("/")
    if anchored:
        pattern = pattern[1:]
    pattern = pattern.strip("/")
    if not pattern or not path:
        return False
    last = pattern.split("/")[-1]
    children = directory or ("*" not in last and "?" not in last and "." not in last)
    if not anchored and "/" not in pattern:
        body = "(?:.*/)?" + glob_body(pattern)
    else:
        body = glob_body(pattern)
    if children:
        body += "(?:/.*)?"
    return re.fullmatch(body, path) is not None


def owners_for(text, path):
    found = []
    for pattern, owners in parse_rules(text):
        if matches(pattern, path):
            found = owners
    return found


def allows(actor, owners, member_of):
    actor = actor.strip().lstrip("@")
    if not actor:
        return False
    for owner in owners:
        name = owner[1:]
        if "/" in name:
            org, team = name.split("/", 1)
            if org and team and member_of(org, team, actor):
                return True
        elif name.lower() == actor.lower():
            return True
    return False


def normalize_version(raw):
    text = raw.strip()
    if not VERSION_RE.fullmatch(text):
        raise ValueError(
            "version must look like 0.2.0 or v0.2.0 (optional prerelease, for example 0.2.0-beta.1)"
        )
    if text[0] in ("v", "V"):
        text = text[1:]
    return text


def team_has_member(org, team, actor, token):
    if not token:
        return False
    url = (
        "https://api.github.com/orgs/"
        + urllib.parse.quote(org)
        + "/teams/"
        + urllib.parse.quote(team)
        + "/memberships/"
        + urllib.parse.quote(actor)
    )
    request = urllib.request.Request(
        url,
        headers={
            "Authorization": "Bearer " + token,
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "kiki-release-gate",
        },
    )
    try:
        with urllib.request.urlopen(request) as response:
            data = json.load(response)
    except urllib.error.HTTPError:
        return False
    return data.get("state") == "active"


def fail(message):
    print("::error::" + message)
    raise SystemExit(1)


def main():
    ref = os.environ.get("GITHUB_REF", "")
    default_branch = os.environ.get("DEFAULT_BRANCH", "").strip()
    actor = os.environ.get("ACTOR", "")
    if not default_branch:
        fail("The repository has no default branch to release from.")
    if ref != "refs/heads/" + default_branch:
        fail(
            "Run this workflow from the "
            + default_branch
            + " branch. The selected ref is "
            + (ref or "(empty)")
            + "."
        )

    codeowners_path = os.environ.get("CODEOWNERS", ".github/CODEOWNERS")
    try:
        with open(codeowners_path, encoding="utf-8") as handle:
            text = handle.read()
    except OSError as err:
        fail("Cannot read " + codeowners_path + ": " + str(err))

    owners = owners_for(text, WORKFLOW_PATH)
    if not owners:
        fail("CODEOWNERS has no owner for " + WORKFLOW_PATH + ".")

    token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN") or ""

    def member_of(org, team, name):
        return team_has_member(org, team, name, token)

    if not allows(actor, owners, member_of):
        fail(
            "@"
            + actor.strip().lstrip("@")
            + " cannot run this workflow. Only a code owner of "
            + WORKFLOW_PATH
            + " can release ("
            + ", ".join(owners)
            + ")."
        )

    try:
        version = normalize_version(os.environ.get("RELEASE_VERSION", ""))
    except ValueError as err:
        fail(str(err))

    tag = "v" + version
    output = os.environ.get("GITHUB_OUTPUT")
    line = "version=" + version + "\ntag=" + tag + "\n"
    if output:
        with open(output, "a", encoding="utf-8") as handle:
            handle.write(line)
    else:
        sys.stdout.write(line)


def self_test():
    def owners(text, path):
        return owners_for(text, path)

    def check(cond, message):
        if not cond:
            raise SystemExit("self-test failed: " + message)

    star = "* @minhtri1396\n"
    check(owners(star, "src/app.js") == ["@minhtri1396"], "* owns a nested file")
    check(owners(star, WORKFLOW_PATH) == ["@minhtri1396"], "* owns the release workflow")

    later = "* @minhtri1396\n*.js @js-owner # inline\n"
    check(owners(later, "src/app.js") == ["@js-owner"], "last match wins for js")
    check(owners(later, "src/app.ts") == ["@minhtri1396"], "non-js stays with *")

    logs = "/build/logs/ @doctocat\n"
    check(owners(logs, "build/logs/out.txt"), "anchored logs directory")
    check(owners(logs, "build/logs/sub/out.txt"), "anchored logs subdirectory")
    check(not owners(logs, "build/other/out.txt"), "sibling directory is not owned")
    check(not owners(logs, "x/build/logs/out.txt"), "anchored pattern is not nested")

    docs_star = "docs/* @docs\n"
    check(owners(docs_star, "docs/getting-started.md"), "docs/* matches one level")
    check(not owners(docs_star, "docs/build-app/troubleshooting.md"), "docs/* ignores nested files")

    apps = "apps/ @octocat\n"
    check(owners(apps, "apps/a"), "apps/ at the root")
    check(owners(apps, "foo/apps/a"), "apps/ anywhere")
    check(not owners(apps, "other/a"), "apps/ does not match other paths")

    root_docs = "/docs/ @doctocat\n"
    check(owners(root_docs, "docs/a"), "root docs file")
    check(owners(root_docs, "docs/sub/a"), "root docs nested file")
    check(not owners(root_docs, "foo/docs/a"), "root docs ignores nested docs folders")

    any_logs = "**/logs @octocat\n"
    check(owners(any_logs, "build/logs/file"), "**/logs matches files inside")
    check(owners(any_logs, "deeply/nested/logs/file"), "**/logs matches a deep directory")
    check(not owners(any_logs, "build/log/file"), "**/logs does not match a different name")

    exact = ".github/workflows/release.yml @release\n* @minhtri1396\n"
    check(owners(exact, WORKFLOW_PATH) == ["@minhtri1396"], "a later * replaces an exact owner")

    def nobody(_org, _team, _actor):
        return False

    def member(org, team, actor):
        return org == "acme" and team == "release" and actor.lower() == "ada"

    check(allows("MinhTri1396", ["@minhtri1396"], nobody), "user owner ignores case")
    check(not allows("other", ["@minhtri1396"], nobody), "another user is refused")
    check(allows("ada", ["@acme/release"], member), "team member is allowed")
    check(not allows("ada", ["@acme/other"], member), "a different team is refused")
    check(not allows("", ["@minhtri1396"], nobody), "an empty actor is refused")

    check(normalize_version("0.2.0") == "0.2.0", "plain version")
    check(normalize_version("v0.2.0") == "0.2.0", "v prefix")
    check(normalize_version("v0.2.0-beta.1") == "0.2.0-beta.1", "prerelease")
    for bad in ("", "1.2", "01.2.3", "0.2.0;touch", "v", "0.2.0 beta"):
        try:
            normalize_version(bad)
        except ValueError:
            continue
        raise SystemExit("self-test failed: accepted bad version " + bad)

    print("self-test ok")


if __name__ == "__main__":
    if "--self-test" in sys.argv:
        self_test()
    else:
        main()
