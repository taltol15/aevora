"""A stand-in for Aevora Cloud, for the kernel's cloud self-test.

QEMU starts it for each TCP connection to 10.0.2.104:80 (guestfwd), with the
connection on stdin/stdout. It keeps state in a JSON file between
connections and speaks just enough of the real API: link codes, /me, logout
and the files API. Usage: test-cloud.py <state.json>
"""
import json
import os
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


def main():
    method, target, headers, body = read_request()
    url = urlparse(target)
    state = load()
    if method == "POST" and url.path == "/api/id/link/claim":
        code = json.loads(body or b"{}").get("code")
        if code != CODE or state.get("claimed"):
            return reply(400, {"error": "That code is wrong or expired."})
        state["claimed"] = True
        state["device"] = json.loads(body).get("device")
        save(state)
        return reply(200, {"token": TOKEN, "user": {"id": "u1", "name": "Tal", "role": "owner"}})
    if headers.get("authorization") != f"Bearer {TOKEN}" or state.get("signed_out"):
        return reply(401, {"error": "Sign in required"})
    path = unquote(parse_qs(url.query).get("path", [""])[0])
    files = state.setdefault("files", {})
    if method == "GET" and url.path == "/api/id/me":
        return reply(200, {"user": {"id": "u1", "name": "Tal"}, "devices": [{"id": "a"}, {"id": "b"}], "passkeys": []})
    if method == "POST" and url.path == "/api/id/logout":
        state["signed_out"] = True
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
