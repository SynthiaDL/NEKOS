"""Isolated Sol structured calls via the project's existing zero-tool RPC policy.

Uses Codex account authentication, not a pasted OpenAI API key. No NEKOS storage.
Each call is a fresh thread with the complete experimental input.
"""
import collections
import json
from pathlib import Path
import queue
import subprocess
import tempfile
import threading
import time


ZERO_TOOLS = {
    "web_search": "disabled", "tools": {"view_image": False},
    "agents": {"enabled": False}, "apps": {"_default": {"enabled": False}}, "mcp_servers": {},
    "features": {key: False for key in ["shell_tool", "unified_exec", "multi_agent", "goals",
        "image_generation", "sleep_tool", "browser_use", "computer_use", "apps", "plugins",
        "skill_search", "tool_suggest"]},
}
FORBIDDEN = {"commandExecution", "fileChange", "mcpToolCall", "dynamicToolCall", "collabAgentToolCall",
             "subAgentActivity", "webSearch", "imageView", "imageGeneration", "sleep", "functionCallOutput"}


class CodexProbe:
    def __enter__(self):
        self.folder = Path(tempfile.mkdtemp(prefix="nekos-facet-sol-"))
        self.stderr = (self.folder / "app-server.stderr.log").open("w")
        self.proc = subprocess.Popen(["codex", "app-server", "-c", "mcp_servers={}", "-c",
            "apps._default.enabled=false", "--listen", "stdio://"], stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=self.stderr, text=True, bufsize=1)
        self.events = queue.Queue()
        self.pending = collections.deque()
        self.counter = 0
        def read():
            for line in self.proc.stdout:
                try:
                    self.events.put(json.loads(line))
                except json.JSONDecodeError:
                    self.events.put({"fatal": "Malformed app-server stdout"})
            self.events.put({"fatal": "app-server EOF"})
        self.reader = threading.Thread(target=read, daemon=True)
        self.reader.start()
        try:
            self.request("initialize", {"clientInfo": {"name": "nekos", "title": "NEKOS facet probe", "version": "0.1.0"},
                                        "capabilities": {"experimentalApi": True}})
            self.send({"method": "initialized", "params": {}})
        except BaseException:
            self.__exit__(None, None, None)
            raise
        return self

    def __exit__(self, *_):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        self.proc.stdin.close()
        self.reader.join(timeout=2)
        self.proc.stdout.close()
        self.stderr.close()

    def send(self, value):
        self.proc.stdin.write(json.dumps(value, ensure_ascii=False) + "\n")
        self.proc.stdin.flush()

    def receive(self, timeout):
        value = self.events.get(timeout=max(0.01, timeout))
        if "fatal" in value:
            raise RuntimeError(value["fatal"])
        if "id" in value and "method" in value:
            self.send({"id": value["id"], "error": {"code": -32601, "message": "Probe disallows tool/server requests"}})
            raise RuntimeError("Forbidden server request: " + value["method"])
        return value

    def request(self, method, params):
        self.counter += 1
        id_ = self.counter
        self.send({"id": id_, "method": method, "params": params})
        deadline = time.monotonic() + 60
        while True:
            event = self.receive(deadline - time.monotonic())
            if event.get("id") == id_:
                if "error" in event:
                    raise RuntimeError(str(event["error"]))
                return event["result"]
            self.pending.append(event)

    def call(self, system, text, schema):
        start = time.monotonic()
        thread = self.request("thread/start", {
            "model": "gpt-5.6-sol", "cwd": str(self.folder), "approvalPolicy": "never",
            "sandbox": "danger-full-access", "baseInstructions": system, "developerInstructions": "",
            "serviceName": "nekos", "dynamicTools": [], "environments": [],
            "selectedCapabilityRoots": [], "runtimeWorkspaceRoots": [], "config": ZERO_TOOLS,
        })
        if thread.get("model") not in (None, "gpt-5.6-sol"):
            raise RuntimeError("Unexpected resolved model: " + thread["model"])
        thread_id = thread["thread"]["id"]
        turn = self.request("turn/start", {"threadId": thread_id, "input": [{"type": "text", "text": text}],
                                           "model": "gpt-5.6-sol", "effort": "medium", "outputSchema": schema})
        turn_id = turn["turn"]["id"]
        message, usage, completed = None, None, False
        deadline = start + 360
        while not (completed and message is not None and usage is not None):
            event = self.pending.popleft() if self.pending else self.receive(deadline - time.monotonic())
            p = event.get("params", {})
            if p.get("threadId") != thread_id:
                continue
            method = event.get("method")
            if method in ("item/started", "item/completed"):
                item = p.get("item", {})
                if item.get("type") in FORBIDDEN:
                    raise RuntimeError("Forbidden tool: " + item["type"])
                if method == "item/completed" and item.get("type") == "agentMessage":
                    message = item["text"]
            elif method == "thread/tokenUsage/updated":
                usage = p["tokenUsage"]["last"]
            elif method == "turn/completed":
                if p["turn"]["status"] != "completed":
                    raise RuntimeError("Codex turn failed: " + json.dumps(p["turn"]))
                completed = True
        return {"value": json.loads(message), "duration_ms": round((time.monotonic() - start) * 1000),
                "usage": {"promptTokenCount": usage.get("inputTokens", 0),
                          "cachedContentTokenCount": usage.get("cachedInputTokens", 0),
                          "candidatesTokenCount": max(0, usage.get("outputTokens", 0) - usage.get("reasoningOutputTokens", 0)),
                          "thoughtsTokenCount": usage.get("reasoningOutputTokens", 0),
                          "totalTokenCount": usage.get("totalTokens", 0)},
                "thread_id": thread_id, "turn_id": turn_id}
