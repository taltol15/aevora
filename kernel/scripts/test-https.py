"""A one-shot HTTPS server for the TLS self-test.

QEMU starts it for each TCP connection the kernel opens to the forwarded
address (guestfwd), with the connection on stdin/stdout. TLS runs over memory
buffers, so no socket is needed. Usage: test-https.py <cert.pem> <key.pem>
"""
import os
import ssl
import sys

cert, key = sys.argv[1], sys.argv[2]
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(cert, key)
incoming, outgoing = ssl.MemoryBIO(), ssl.MemoryBIO()
tls = ctx.wrap_bio(incoming, outgoing, server_side=True)


def flush():
    data = outgoing.read()
    if data:
        os.write(1, data)


def feed():
    data = os.read(0, 65536)
    if not data:
        flush()
        sys.exit(0)
    incoming.write(data)


def until_done(step):
    while True:
        try:
            return step()
        except ssl.SSLWantReadError:
            flush()
            feed()


try:
    until_done(tls.do_handshake)
    flush()
    request = b""
    while b"\r\n\r\n" not in request:
        request += until_done(lambda: tls.read(4096))
    body = b"Hello over TLS. The Aevora Kernel checked this server's certificate.\n"
    tls.write(b"HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\nServer: aevora-tls-test\r\n\r\n" + body)
    flush()
    try:
        tls.unwrap()
    except (ssl.SSLWantReadError, ssl.SSLError):
        pass
    flush()
except (ssl.SSLError, OSError):
    # The client refused our certificate: that's what some tests expect.
    flush()
