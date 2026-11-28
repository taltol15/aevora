#!/usr/bin/env bash
# Certificates for the TLS self-test, made fresh for each run (never shipped):
#   ca.der          a throwaway certificate authority, trusted only by the self-test boot
#   server.pem/key  for 10.0.2.101, signed by that CA
#   self.pem/key    a self-signed certificate for 10.0.2.103 (must be rejected)
# 10.0.2.102 serves server.pem too, so the name check must fail there.
set -euo pipefail
OUT="${1:-target/tls}"
rm -rf "$OUT"; mkdir -p "$OUT"; cd "$OUT"
q() { "$@" >/dev/null 2>&1; }
q openssl ecparam -name prime256v1 -genkey -noout -out ca.key
q openssl req -x509 -new -key ca.key -sha256 -days 7 -subj "/CN=Aevora Self-Test CA" -out ca.pem \
  -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign"
q openssl x509 -in ca.pem -outform der -out ca.der
q openssl ecparam -name prime256v1 -genkey -noout -out server.key
q openssl req -new -key server.key -subj "/CN=10.0.2.101" -out server.csr
printf 'subjectAltName=IP:10.0.2.101\nbasicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n' > server.ext
q openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 7 -sha256 -extfile server.ext -out server.pem
q openssl req -x509 -new -key server.key -sha256 -days 7 -subj "/CN=10.0.2.103" -out self.pem \
  -addext "subjectAltName=IP:10.0.2.103" -addext "basicConstraints=CA:FALSE"
cp server.key self.key
echo "$OUT"
