"""The made-up forge and agent both apps talk to: `gh` answers from files, every time the same, and
an agent streams one long answer at a steady rate. Nothing here reaches a network.

Twelve pull requests to review, two of them special: BIG has forty files and about four thousand
changed lines, and TALK has forty threads.
"""

import json
import os
from pathlib import Path
import random
import sys

BIG, TALK, COUNT = 1, 2, 12
WORDS = "ledger row batch export stream total price invoice cursor retry window page table index worker queue event payload schema tenant".split()
CHUNKS, PER_SECOND = 600, 60


def lines(rng, n):
    for i in range(n):
        a, b, c = (rng.choice(WORDS) for _ in range(3))
        yield rng.choice([
            f"    let {a}_{b} = self.{c}s.get({i}).cloned().ok_or(Error::Missing)?;",
            f"    // The {a} keeps its {b} until the {c} is written.",
            f"    if {a}.is_empty() || {b}_count > {i} {{ return Err(Error::{c.title()}(\"{a} {b}\".into())); }}",
            f"    fn {a}_{b}(&self, {c}: &str) -> Result<Vec<{a.title()}>, Error> {{",
            "    }",
            "",
        ])


def patch(rng, hunks, each):
    out, at = [], 1
    for _ in range(hunks):
        body, old, new = [], 0, 0
        for text in lines(rng, each):
            kind = rng.choice("  -+~")
            if kind in " -~":
                old += 1
            if kind in " +~":
                new += 1
            body += [f"-{text}", f"+{text.replace('self', 'this').replace('The', 'Each')}"] if kind == "~" else [kind + text]
        out += [f"@@ -{at},{old} +{at},{new} @@ impl Ledger {{", *body]
        at += each + 40
    return "\n".join(out)


def files(n):
    rng = random.Random(n)
    many, hunks, each = (40, 5, 25) if n == BIG else (3 + n, 2, 20)
    out = []
    for i in range(many):
        said = patch(rng, hunks, each)
        added, removed = (sum(line[:1] == c for line in said.splitlines()) for c in "+-")
        folder = rng.choice(["src/ledger", "src/export", "src/web/routes", "tests"])
        out.append({"filename": f"{folder}/{rng.choice(WORDS)}_{i}.rs", "status": "modified", "changes": added + removed, "additions": added, "deletions": removed, "patch": said})
    return sorted(out, key=lambda f: f["filename"])


def prose(rng, n):
    return " ".join(rng.choice(WORDS) for _ in range(n)).capitalize() + "."


def pull(n):
    rng = random.Random(100 + n)
    at = f"2026-12-{n:02}T09:00:00Z"
    changed = files(n)
    who = rng.choice([("ann", "Ann Birk"), ("devika", "Devika Rao"), ("maya", "Maya Lind")])
    return {"id": f"PR_{n}", "number": n, "title": {BIG: "Stream every export in batches", TALK: "Retry failed deliveries"}.get(n, prose(rng, 5)[:-1]),
            "url": f"https://github.com/acme/ledger/pull/{n}", "createdAt": at, "updatedAt": at, "mergedAt": None, "closedAt": None, "state": "OPEN", "isDraft": False,
            "headRefName": f"work-{n}", "headRefOid": f"{n:040x}", "baseRefName": "main", "mergeStateStatus": "CLEAN", "totalCommentsCount": 40 if n == TALK else 0,
            "body": "\n\n".join(prose(rng, 40) for _ in range(4)), "additions": sum(f["additions"] for f in changed), "deletions": sum(f["deletions"] for f in changed), "changedFiles": len(changed),
            "repository": {"nameWithOwner": "acme/ledger", "name": "ledger"}, "author": {"login": who[0], "name": who[1]},
            "reviewRequests": {"nodes": [{"requestedReviewer": {"login": "me", "name": "Me"}}]}, "latestReviews": {"nodes": []}, "labels": {"nodes": []},
            "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]},
            "timelineItems": {"nodes": [{"createdAt": at, "actor": {"login": who[0]}, "requestedReviewer": {"login": "me"}}]}}


def talk():
    rng = random.Random(7)
    return [{"id": i, "body": f"{prose(rng, 25)}\n\n```rust\n{chr(10).join(lines(rng, 4))}\n```\n\n- {prose(rng, 8)}\n- `{rng.choice(WORDS)}` {prose(rng, 8)}", "user": {"login": rng.choice(["ann", "devika", "maya"])},
             "created_at": f"2026-12-02T10:{i:02}:00Z", "updated_at": f"2026-12-02T10:{i:02}:00Z", "html_url": f"https://github.com/acme/ledger/pull/{TALK}#c{i}"} for i in range(1, 41)]


def write(folder):
    folder.mkdir(parents=True, exist_ok=True)

    def put(name, value):
        (folder / f"{name}.json").write_text(json.dumps(value))

    found = lambda nodes: {"data": {"viewer": {"login": "me", "name": "Me"}, "search": {"pageInfo": {"hasNextPage": False}, "nodes": nodes}}}
    put("open", found([pull(n) for n in range(1, COUNT + 1)]))
    put("none", found([]))
    put("talk", talk())
    for n in range(1, COUNT + 1):
        put(f"files-{n}", files(n))
        put(f"pull-{n}", {"state": "open", "number": n, "commits": 1, "base": {"sha": "a" * 40}, "head": {"sha": f"{n:040x}"}, "requested_reviewers": [{"login": "me"}], "requested_teams": []})
    script(folder / "gh", f"""#!/bin/sh
cd '{folder}' || exit 1
echo "$(date +%T.%3N) $(printf '%s' "$*" | tr '\\n' ' ' | tr -s ' ' | cut -c1-150)" >>calls.log
case "$*" in *-X* | *--input* | *mutation*) echo "$*" >>writes.log; echo 'nothing is written here' >&2; exit 1 ;; esac
all="$*" n=${{all#*pulls/}} n=${{n%%[!0-9]*}}
case "$*" in
  *"is:open review-requested"*) cat open.json ;;
  *is:pr*) cat none.json ;;
  *"states: PENDING"*) echo '{{"data":{{"node":{{"reviews":{{"nodes":[]}}}}}}}}' ;;
  *reviewThreads*) echo '{{"data":{{"repository":{{"pullRequest":{{"reviewThreads":{{"nodes":[]}}}}}}}}}}' ;;
  *graphql*) echo '{{"data":{{}}}}' ;;
  *issues/{TALK}/comments*) cat talk.json ;;
  *pulls/*/files*) cat "files-$n.json" ;;
  *check-runs*) echo '{{"total_count":0,"check_runs":[]}}' ;;
  *pulls/[0-9] | *pulls/[0-9][0-9]) cat "pull-$n.json" ;;
  *user) echo '{{"login":"me"}}' ;;
  *) echo '[]' ;;
esac
""")
    script(folder / "glab", "#!/bin/sh\necho 'glab: 401 Unauthorized' >&2\nexit 1\n")
    script(folder / "opencode", f"#!/bin/sh\nexec /usr/bin/python3 -I '{Path(__file__).resolve()}' --agent '{folder}'\n")


def script(path, text):
    path.write_text(text)
    path.chmod(0o755)


def settings(folder, version):
    """The settings both apps start from: the same keys, as the port reads the Rust app's."""
    return {"activeForge": "github", "gitlabEnabled": False, "ghPath": str(folder / "gh"), "glabPath": str(folder / "glab"), "whatsNewSeen": version,
            "agentCommands": {"opencode": f"{folder}/opencode acp"}, "askAgent": "opencode", "notifications": False, "autoUpdate": False}


def agent():
    """An ACP agent. Its answer is the same every time: prose, lists and code, a few words a chunk."""
    import time

    def say(**message):
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
        sys.stdout.flush()

    rng = random.Random(3)
    answer = ""
    while len(answer) < CHUNKS * 14:
        answer += f"## {prose(rng, 4)}\n\n{prose(rng, 50)}\n\n- {prose(rng, 9)}\n- **{rng.choice(WORDS)}** {prose(rng, 9)}\n\n```rust\n{chr(10).join(lines(rng, 5))}\n```\n\n"
    model = {"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "acme/one", "options": [{"value": "acme/one", "name": "One"}]}
    opened = 0
    for line in sys.stdin:
        asked = json.loads(line)
        if "id" not in asked or "method" not in asked:
            continue
        opened += asked["method"] == "session/new"
        reply = {"initialize": {"protocolVersion": 1, "agentCapabilities": {}}, "session/new": {"sessionId": f"s{opened}", "configOptions": [model]}}.get(asked["method"], {})
        if asked["method"] == "session/prompt":
            (Path(sys.argv[2]) / "asked.log").open("a").write("asked\n")
            begun = time.monotonic()
            for i in range(CHUNKS):
                say(method="session/update", params={"sessionId": asked["params"]["sessionId"], "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": answer[i * 14 : i * 14 + 14]}}})
                time.sleep(max(0, begun + (i + 1) / PER_SECOND - time.monotonic()))
            reply = {"stopReason": "end_turn"}
        say(id=asked["id"], result=reply)


if __name__ == "__main__":
    agent() if sys.argv[1] == "--agent" else write(Path(os.path.abspath(sys.argv[1])))
