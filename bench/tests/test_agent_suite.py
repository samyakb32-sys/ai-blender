"""Offline checks of the agent task suite: no network, no API key.

Run from the repository root after `cargo build --release`:

    python3 -m pytest bench/tests
"""

from __future__ import annotations

import json
from types import SimpleNamespace as NS

import pytest

from bench.e3bench import agent

pytestmark = pytest.mark.skipif(not agent.Path(agent.BIN).exists(), reason="engine3d binary not built")


def test_checkers_reject_the_untouched_setup():
    assert agent.selftest(agent.TASKS) == []


@pytest.mark.parametrize("detail", ["brief", "full"])
def test_reference_solutions_pass(detail):
    for task in agent.TASKS:
        ep = agent.run_episode(task, "scripted", detail, 0)
        assert ep.success, (task.id, ep.reasons)
        assert ep.failed_calls == 0


@pytest.mark.parametrize("task", [t for t in agent.TASKS if t.id.startswith("scene_")], ids=lambda t: t.id)
def test_scene_checkers_need_every_rule(task, tmp_path):
    ops = task.reference[0][1]["ops"]
    for i, op in enumerate(ops):
        if not op["op"].startswith("constraint."):
            continue
        mcp = agent.Mcp(str(tmp_path))
        try:
            mcp.full("apply", {"scene": agent.SCENE, "ops": task.setup})
            assert mcp.full("apply", {"scene": agent.SCENE, "ops": ops[:i] + ops[i + 1:]})["ok"]
            assert task.check(mcp), f"passes without {op['id']}"
        finally:
            mcp.close()


class FakeClient:
    """Stands in for anthropic.Anthropic: replays the framing task's reference calls as
    tool_use blocks, with one bad call first, and records what the loop sends back."""

    def __init__(self, task):
        self.sent = []
        self.script = [[("inspect", {"scene": agent.SCENE, "nodes": ["nope"]})]]  # fails: unknown node
        self.script += [[(n, a)] for n, a in task.reference]
        self.beta = NS(messages=NS(create=self.create))

    def create(self, **kw):
        self.sent.append(kw)
        usage = NS(input_tokens=100, output_tokens=20, cache_read_input_tokens=50, cache_creation_input_tokens=0)
        if not self.script:
            return NS(stop_reason="end_turn", usage=usage, content=[NS(type="text", text="Done.")])
        calls = self.script.pop(0)
        blocks = [NS(type="tool_use", id=f"tu{len(self.sent)}_{i}", name=n, input=a) for i, (n, a) in enumerate(calls)]
        return NS(stop_reason="tool_use", usage=usage, content=blocks)


def test_claude_loop_with_a_fake_client():
    task = next(t for t in agent.TASKS if t.id == "framing")
    fake = FakeClient(task)
    ep = agent.run_episode(task, "claude", "brief", 0, client=fake, model="fake")
    assert ep.success, ep.reasons
    # One bad call, then the one-call reference (camera.frame + render), then end_turn.
    assert ep.tool_calls == 2 and ep.failed_calls == 1 and ep.turns == 3
    assert ep.input_tokens == 3 * 150 and ep.cache_read_tokens == 3 * 50 and ep.output_tokens == 3 * 20
    first = fake.sent[0]
    assert all("detail" not in t["input_schema"]["properties"] for t in first["tools"])
    assert first["fallbacks"] == "default" and first["thinking"] == {"type": "adaptive"}
    # Tool results: the failed call is flagged; renders come back as image blocks.
    results = [m for m in fake.sent[-1]["messages"] if m["role"] == "user" and isinstance(m["content"], list)]
    assert results[0]["content"][0]["is_error"] is True
    kinds = {c["type"] for r in results for c in r["content"][0]["content"]}
    assert kinds == {"text", "image"}
    assert json.loads(results[0]["content"][0]["content"][0]["text"])  # error body is JSON


def test_external_session_replays_state(tmp_path, capsys):
    """The command-per-call session (used by subagents) keeps scene state, flags failed
    calls, saves render previews and scores the result."""
    d = tmp_path / "s"
    agent.session_start("place_crate", "brief", d)
    assert agent.session_call(d, "inspect", '{"scene": "task", "nodes": ["nope"]}') == 0
    assert agent.session_call(d, "apply", json.dumps({"scene": "task", "ops": [
        {"op": "node.update", "id": "crate_01", "translation": [0.3, 0.95, -0.2]}]})) == 0
    assert agent.session_call(d, "render", json.dumps({"scene": "task", "camera": "cam"})) == 0  # no camera: fails
    out = tmp_path / "res"
    capsys.readouterr()
    agent.session_finish(d, str(out), "test", "")
    result = json.loads(capsys.readouterr().out)
    assert result == {"solved": True, "reasons": [], "tool_calls": 3, "failed_calls": 2}
    ep = json.loads((out / "episodes.jsonl").read_text())
    assert ep["agent"] == "test" and ep["calls"][1]["ops"] == ["node.update"]
