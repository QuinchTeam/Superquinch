"""Exercise Superquinch over ACP v1 without installing or impersonating an IDE."""

import asyncio
import json
import subprocess
import sys
import tempfile
from contextlib import asynccontextmanager, suppress
from pathlib import Path


def require(condition, message):
    # Keep checks active even under python -O.
    if not condition:
        raise RuntimeError(message)


class Client:
    def __init__(self, process):
        self.process = process
        self.sequence = 0

    async def call(self, method, params, error=None):
        self.sequence += 1
        request = {"jsonrpc": "2.0", "id": self.sequence, "method": method, "params": params}
        frame = json.dumps(request, ensure_ascii=False).encode("utf-8") + b"\n"
        # Exercise split messages, including a split inside the UTF-8 prompt.
        split = frame.index(b"\xc3") + 1 if b"\xc3" in frame else len(frame) // 2
        for part in (frame[:split], frame[split:]):
            self.process.stdin.write(part)
            await self.process.stdin.drain()
            await asyncio.sleep(0)  # Yield the loop without a timing assumption.

        updates = []
        for _ in range(256):
            # StreamReader buffers fragmented reads until a complete line.
            line = await self.process.stdout.readline()
            require(line.endswith(b"\n"), f"{method} ended before a full response")
            packet = json.loads(line.decode("utf-8"))
            require(packet["jsonrpc"] == "2.0", "unexpected JSON-RPC version")
            if packet.get("method") == "session/update" and "id" not in packet:
                updates.append(packet["params"])
                continue
            require("method" not in packet and type(packet["id"]) is int
                    and packet["id"] == self.sequence,
                    f"{method} received an unrelated message")
            if error is not None:
                require(not updates and "result" not in packet and packet["error"]["code"] == error,
                        f"{method} should have failed with {error}")
                return
            require("error" not in packet and isinstance(packet.get("result"), dict),
                    f"{method} failed or returned a malformed result")
            return packet["result"], updates
        raise RuntimeError(f"{method} exceeded the update limit")


def messages(updates, session):
    """Join streamed text chunks while retaining their speaker and order."""
    result = []
    for item in updates:
        require(item["sessionId"] == session, "cross-session update")
        update = item["update"]
        role = update["sessionUpdate"]
        require(role not in ("subagent_update", "notice"), "unnegotiated optional update")
        if role in ("user_message_chunk", "agent_message_chunk"):
            require(update["content"]["type"] == "text", "unexpected non-text output")
            if not result or result[-1][0] != role:
                result.append([role, ""])
            result[-1][1] += update["content"]["text"]
    return result


async def prompt(client, session, text):
    result, updates = await client.call("session/prompt", {
        "sessionId": session, "prompt": [{"type": "text", "text": text}],
    })
    require(result["stopReason"] == "end_turn", "fake turn did not finish")
    expected = f"words={len(text.split())} lines=1 bytes={len(text.encode('utf-8'))}"
    require(messages(updates, session) == [["agent_message_chunk", expected]],
            "wrong fake count or duplicate response")
    return expected


@asynccontextmanager
async def bridge(command, project, env):
    process = await asyncio.create_subprocess_exec(
        *command, cwd=project, env=env, limit=1024 * 1024,
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
    )
    try:
        client = Client(process)
        hello, _ = await client.call("initialize", {
            "protocolVersion": 1, "clientCapabilities": {},
            "clientInfo": {"name": "superquinch-ide-contract", "version": "1"},
        })
        require(hello["protocolVersion"] == 1, "incompatible ACP version")
        caps = hello["agentCapabilities"]
        require(caps.get("loadSession") is True, "session replay unavailable")
        for method in ("list", "resume"):
            require(isinstance(caps["sessionCapabilities"].get(method), dict),
                    f"session/{method} unavailable")
        yield client
        process.stdin.close()
        require(not await process.stdout.read(1), "trailing data on ACP stdout")
        require(await process.wait() == 0, "bridge exited unsuccessfully")
    finally:
        if process.returncode is None:
            with suppress(ProcessLookupError):
                process.kill()
            await asyncio.wait_for(process.communicate(), timeout=5)


async def exercise(command, project, env):
    scope = {"cwd": str(project), "mcpServers": []}
    text = "hello café world"
    async with bridge(command, project, env) as client:
        await client.call("unknown/method", {}, error=-32601)
        await client.call("session/new", {**scope, "cwd": "."}, error=-32602)
        await client.call("session/new", {**scope, "cwd": env["HOME"]}, error=-31001)
        server = {"name": "denied", "command": str(project / "absent"), "args": [], "env": []}
        await client.call("session/new", {**scope, "mcpServers": [server]}, error=-31001)
        created, _ = await client.call("session/new", scope)
        session = created["sessionId"]
        require(isinstance(session, str) and session, "missing session identifier")
        expected = await prompt(client, session, text)

    reopen = {**scope, "sessionId": session}
    async with bridge(command, project, env) as client:
        page, _ = await client.call("session/list", {"cwd": str(project)})
        listed = [(s["sessionId"], s["cwd"]) for s in page["sessions"]]
        require(listed == [(session, str(project))], "wrong authorized session list")
        _, replay = await client.call("session/load", reopen)
        require(messages(replay, session) == [
            ["user_message_chunk", text], ["agent_message_chunk", expected],
        ], "history was lost, reordered or duplicated")

    async with bridge(command, project, env) as client:
        _, replay = await client.call("session/resume", reopen)
        require(not messages(replay, session), "resume unexpectedly replayed history")
        await prompt(client, session, "second turn")


async def team_turn(command, project, env, previous=None):
    """Drive an owner-selected team and validate the role-specific results."""
    scope = {"cwd": str(project), "mcpServers": []}
    text = "Review the local plan"
    expected = ("\n### logic\n\nwords=6 lines=3 bytes=38\n"
                "\n### tests\n\nwords=7 lines=3 bytes=42\n")
    async with bridge(command + ["--team", "review"], project, env) as client:
        page, _ = await client.call("session/list", {"cwd": str(project)})
        listed = [row["sessionId"] for row in page["sessions"]]
        if previous is None:
            require(not listed, "single sessions appeared in team listing")
            created, _ = await client.call("session/new", scope)
            session = created["sessionId"]
            result, updates = await client.call("session/prompt", {
                "sessionId": session, "prompt": [{"type": "text", "text": text}],
            })
            require(result["stopReason"] == "end_turn", "team did not finish")
            chunks = messages(updates, session)
        else:
            session, _ = previous
            require(listed == [session], "one team should have one editor thread")
            _, updates = await client.call("session/load", {**scope, "sessionId": session})
            chunks = messages(updates, session)
            require(chunks and chunks.pop(0) == ["user_message_chunk", text],
                    "wrong replayed objective")
        require(len(chunks) == 1 and chunks[0][0] == "agent_message_chunk",
                "wrong team response")
        report = chunks[0][1]
        require(report.startswith("[Plan ") and report.endswith(expected)
                and "[logic completed · tests completed]" in report,
                "missing plan, completed state or ordered reports")
        plan = report.splitlines()[0]
        if previous is None:
            print(report.strip())
        else:
            require((session, plan) == previous, "different team or plan after restart")
        return session, plan


def run(binary):
    with tempfile.TemporaryDirectory(prefix="sq-ide-", dir="/tmp") as tmp:
        root = Path(tmp).resolve()
        home, project, managed, store = [root / name for name in ("home", "project", "trees", "store")]
        for directory in (home, project, managed, store):
            directory.mkdir(mode=0o700)
        env = {"HOME": str(home), "PATH": "/usr/bin:/bin", "TMPDIR": str(root)}
        policy = {"repositories": [{
            "name": "demo", "root": str(project), "managed_root": str(managed),
            "trusted": True, "profiles": ["dev"], "checks": [],
            "max_corrections": 0, "elapsed_ms": 60000,
        }]}
        config = store / "workspaces.json"
        config.touch(mode=0o600, exist_ok=False)
        config.write_text(json.dumps(policy), encoding="utf-8")
        teams = store / "teams.json"
        teams.touch(mode=0o600, exist_ok=False)
        teams.write_bytes(Path(__file__).with_name("editor-team.json").read_bytes())
        cli = [str(binary.resolve(strict=True)), "--data-dir", str(store)]

        def control(*args):
            subprocess.run(cli + list(args), env=env, cwd=root, check=True,
                           timeout=20, stdout=subprocess.DEVNULL)

        control("daemon", "start")
        try:
            control("profile", "register", "dev")
            command = cli + ["acp", "--profile", "dev", "--repository", "demo"]
            asyncio.run(asyncio.wait_for(exercise(command, project, env), timeout=45))
            thread = asyncio.run(asyncio.wait_for(team_turn(command, project, env), timeout=45))
            control("daemon", "stop")
            control("daemon", "start")
            replay = team_turn(command, project, env, thread)
            asyncio.run(asyncio.wait_for(replay, timeout=45))
        finally:
            control("daemon", "stop")


if __name__ == "__main__":
    if len(sys.argv) > 2:
        sys.exit("Usage: python3 examples/ide_contract.py [path-to-superquinch]")
    run(Path(sys.argv[1] if len(sys.argv) == 2 else "target/debug/superquinch"))
    print("ACP v1 contract passed for single and team threads, including restart and replay.")
