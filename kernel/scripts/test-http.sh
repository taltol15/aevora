#!/bin/sh
# A one-shot HTTP server for the network self-test. QEMU starts it for each
# TCP connection the kernel makes to 10.0.2.100:80 (guestfwd), with the
# connection on stdin/stdout. Reads the request, sends a fixed page.
while IFS= read -r line; do
  [ "$(printf '%s' "$line" | tr -d '\r')" = "" ] && break
done
printf 'HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\nServer: aevora-test\r\n\r\n'
printf 'Hello from the host, over TCP.\n'
printf 'This page was fetched by the Aevora Kernel network stack.\n'
