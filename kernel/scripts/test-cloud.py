"""A stand-in for Aevora Cloud, for the kernel's cloud self-test.

QEMU starts it for each TCP connection to 10.0.2.104:80 (guestfwd), with the
connection on stdin/stdout. It keeps state in a JSON file between
connections and speaks just enough of the real API: link codes, /me, logout
and the files API. Usage: test-cloud.py <state.json>
"""
import base64
import hashlib
import json
import os
import struct
import sys
import time
from urllib.parse import parse_qs, unquote, urlparse

STATE = sys.argv[1]
CODE = "TEST-CODE"
TOKEN = "aev_kernel_selftest_session"


def load():
    with open(STATE) as f:
        return json.load(f)


def save(state):
    with open(STATE, "w") as f:
        json.dump(state, f)


def read_request():
    raw = b""
    while b"\r\n\r\n" not in raw:
        chunk = os.read(0, 65536)
        if not chunk:
            sys.exit(0)
        raw += chunk
    head, body = raw.split(b"\r\n\r\n", 1)
    lines = head.decode().split("\r\n")
    method, target, _ = lines[0].split(" ", 2)
    headers = {k.strip().lower(): v.strip() for k, v in (l.split(":", 1) for l in lines[1:] if ":" in l)}
    length = int(headers.get("content-length", "0"))
    while len(body) < length:
        chunk = os.read(0, 65536)
        if not chunk:
            break
        body += chunk
    return method, target, headers, body[:length]


def reply(status, body, content_type="application/json", chunked=False):
    if not isinstance(body, bytes):
        body = json.dumps(body).encode()
    head = f"HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nConnection: close\r\n"
    if chunked:
        # Exercise the kernel's chunked decoding: send the body in small pieces.
        parts = [body[i:i + 7] for i in range(0, len(body), 7)]
        payload = b"".join(b"%x\r\n%s\r\n" % (len(p), p) for p in parts) + b"0\r\n\r\n"
        out = (head + "Transfer-Encoding: chunked\r\n\r\n").encode() + payload
    else:
        out = (head + f"Content-Length: {len(body)}\r\n\r\n").encode() + body
    os.write(1, out)


# ── A stand-in model behind the Aevora AI relay ─────────────────────────
# Scripted answers, but it checks requests the way the real API would.

def ai(req):
    def bad(msg):
        return reply(400, {"type": "error", "error": {"type": "invalid_request_error", "message": msg}})
    if req.get("model") not in ("aevora-smart", "aevora-fast") or req.get("stream"):
        return bad("model must be an Aevora tier, without streaming")
    names = {t.get("name") for t in req.get("tools", [])}
    if not {"open_program", "write_file", "read_file", "list_files", "system_info"} <= names:
        return bad("expected the kernel's tools")
    msgs = req.get("messages", [])
    last = msgs[-1]
    blocks = last["content"] if isinstance(last["content"], list) else [{"type": "text", "text": last["content"]}]
    results = [b for b in blocks if b.get("type") == "tool_result"]
    if results:
        # The turn that asked for the tools must come back unchanged, thinking included.
        prev = msgs[-2]["content"]
        if not any(b.get("type") == "thinking" and b.get("signature") == "mock-sig" for b in prev):
            return bad("the assistant turn (with its thinking block) wasn't passed back")
        summary = "; ".join(("error: " if r.get("is_error") else "") + str(r.get("content"))[:80] for r in results)
        return reply(200, {"type": "message", "role": "assistant", "content": [{"type": "text", "text": "Done. " + summary}],
                           "stop_reason": "end_turn", "usage": {"input_tokens": 10, "output_tokens": 5}})
    q = " ".join(b.get("text", "") for b in blocks).lower()
    tool = None
    if "clock" in q:
        tool = ("open_program", {"name": "clock"})
    elif "note" in q:
        tool = ("write_file", {"path": "notes/from-ai.txt", "content": "Remember to water the plants."})
    elif "secret" in q:
        tool = ("read_file", {"path": ".cloud"})
    if tool:
        content = [{"type": "thinking", "thinking": "", "signature": "mock-sig"}, {"type": "text", "text": "On it."},
                   {"type": "tool_use", "id": "toolu_1", "name": tool[0], "input": tool[1]}]
        return reply(200, {"type": "message", "role": "assistant", "content": content, "stop_reason": "tool_use",
                           "usage": {"input_tokens": 10, "output_tokens": 5}})
    history = sum(1 for m in msgs if m["role"] == "assistant")
    return reply(200, {"type": "message", "role": "assistant", "content": [{"type": "text", "text": f"Hello from the stand-in model ({history} earlier answers)."}],
                       "stop_reason": "end_turn", "usage": {"input_tokens": 10, "output_tokens": 5}})


# ── Live files over a WebSocket ──────────────────────────────────────────
# Like the real cloud: a snapshot of /Kernel, then puts and deletes. To let
# the self-test see both directions, every file the kernel puts comes back
# as "echo-<name>", and deleting it deletes the echo.

def ws_send(text):
    data = text.encode()
    head = bytes([0x81])
    if len(data) < 126:
        head += bytes([len(data)])
    elif len(data) < 65536:
        head += bytes([126]) + struct.pack(">H", len(data))
    else:
        head += bytes([127]) + struct.pack(">Q", len(data))
    os.write(1, head + data)


def ws_frames():
    buf = b""
    while True:
        while True:
            if len(buf) >= 2:
                op, ln = buf[0] & 0x0F, buf[1] & 0x7F
                p = 2
                if ln == 126 and len(buf) >= 4:
                    ln, p = struct.unpack(">H", buf[2:4])[0], 4
                elif ln == 127 and len(buf) >= 10:
                    ln, p = struct.unpack(">Q", buf[2:10])[0], 10
                if buf[1] & 0x80 and len(buf) >= p + 4 + ln:
                    mask, data = buf[p:p + 4], buf[p + 4:p + 4 + ln]
                    buf = buf[p + 4 + ln:]
                    yield op, bytes(b ^ mask[i % 4] for i, b in enumerate(data))
                    continue
            break
        chunk = os.read(0, 65536)
        if not chunk:
            return
        buf += chunk


def live(headers, state, folder):
    if headers.get("authorization") != f"Bearer {TOKEN}" or state.get("signed_out"):
        return reply(401, {"error": "Sign in required"})
    key = headers.get("sec-websocket-key", "")
    accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
    os.write(1, f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n".encode())
    files = state.setdefault("files", {})
    inside = lambda p: folder == "/" or p.startswith(folder.rstrip("/") + "/")
    snap = [{"path": p, "content": f["content"], "modified": f["modified"]} for p, f in files.items() if inside(p)]
    ws_send(json.dumps({"type": "snapshot", "files": snap}))
    for op, data in ws_frames():
        if op == 8:
            os.write(1, b"\x88\x00")
            return
        if op != 1:
            continue
        m = json.loads(data)
        path = m.get("path", "")
        name = path.rsplit("/", 1)[-1]
        state = load()
        files = state.setdefault("files", {})
        echo = f"{path.rsplit('/', 1)[0]}/echo-{name}"
        if m.get("type") == "put":
            files[path] = {"content": m["content"], "modified": int(time.time() * 1000)}
            if not name.startswith("echo-"):
                files[echo] = {"content": m["content"].upper(), "modified": int(time.time() * 1000)}
                ws_send(json.dumps({"type": "put", "path": echo, "content": m["content"].upper(), "modified": 0}))
        elif m.get("type") == "delete":
            files.pop(path, None)
            if not name.startswith("echo-") and files.pop(echo, None) is not None:
                ws_send(json.dumps({"type": "delete", "path": echo}))
        save(state)


def main():
    method, target, headers, body = read_request()
    url = urlparse(target)
    state = load()
    if method == "POST" and url.path == "/api/id/link/claim":
        code = json.loads(body or b"{}").get("code")
        if code != CODE or state.get("claimed"):
            return reply(400, {"error": "That code is wrong or expired."})
        state["claimed"] = True
        state["signed_out"] = False
        state["device"] = json.loads(body).get("device")
        save(state)
        return reply(200, {"token": TOKEN, "user": {"id": "u1", "name": "Tal", "role": "owner"}})
    if headers.get("authorization") != f"Bearer {TOKEN}" or state.get("signed_out"):
        return reply(401, {"error": "Sign in required"})
    if method == "POST" and url.path == "/api/ai/aevora/v1/messages":
        return ai(json.loads(body or b"{}"))
    if url.path == "/api/files/live":
        return live(headers, state, parse_qs(url.query).get("folder", ["/"])[0])
    path = unquote(parse_qs(url.query).get("path", [""])[0])
    files = state.setdefault("files", {})
    if method == "GET" and url.path == "/api/id/me":
        return reply(200, {"user": {"id": "u1", "name": "Tal"}, "devices": [{"id": "a"}, {"id": "b"}], "passkeys": []})
    if method == "POST" and url.path == "/api/id/logout":
        state["signed_out"] = True
        state["claimed"] = False  # the test can link again
        save(state)
        return reply(200, {"ok": True})
    if method == "GET" and url.path == "/api/files":
        listing = [{"path": p, "size": len(f["content"].encode()), "modified": f["modified"]} for p, f in sorted(files.items())]
        return reply(200, {"files": listing}, chunked=True)
    if url.path == "/api/files/content":
        if not path.startswith("/") or ".." in path:
            return reply(400, {"error": "bad path"})
        if method == "GET":
            if path not in files:
                return reply(404, {"error": "No such file"})
            return reply(200, files[path]["content"].encode(), "text/plain; charset=utf-8")
        if method == "PUT":
            files[path] = {"content": body.decode(), "modified": int(time.time() * 1000)}
            save(state)
            return reply(200, {"ok": True, "path": path})
    return reply(404, {"error": "Not found"})


main()
