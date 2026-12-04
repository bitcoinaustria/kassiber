These are public, synthetic TLS test fixtures. The server key is deliberately
checked in for owned-loopback tests; it is not a wallet key or production
credential. The leaf covers `localhost` and `hidden.onion`, and deliberately
omits IP SANs so the same listener can test hostname refusal. The signing CA
private key is not needed by tests and is not included.

The backend pin regressions add three self-signed RSA certificates valid for
100 years from generation: `lnd-ca` has CA:TRUE, keyCertSign, digitalSignature,
keyEncipherment, serverAuth and a localhost SAN; `openssl-ca` uses default
`openssl req -x509` CA extensions plus that SAN; `cn-only` names localhost only
in the CN. Their public test keys are included for loopback parity with Python's
`ssl.create_default_context(cafile=...)`. `cn-san-conflict` reuses the lnd test
key and names localhost in CN but wrong.invalid in SAN, pinning SAN precedence.
All were generated locally with `openssl req -x509 -newkey rsa:2048 -nodes
-days 36500 -subj /CN=localhost` and the indicated `-addext` settings.

`expired` is a self-signed `localhost` certificate (serverAuth, localhost SAN)
valid only from 2020-01-01 to 2021-01-01, for the expired-certificate
regressions. It was generated with `openssl req -x509 -newkey rsa:2048 -nodes
-subj /CN=localhost -addext subjectAltName=DNS:localhost -addext
extendedKeyUsage=serverAuth -not_before 20200101000000Z -not_after
20210101000000Z`.

`lnd-leaf` is an ordinary server certificate (CN `lnd-leaf`, localhost SAN,
serverAuth, CA:FALSE) issued by `lnd-ca`'s key, for the regressions where a
confirmed exact pin of `lnd-ca` must not accept another leaf it signed. It was
generated with `openssl req -new -newkey rsa:2048 -nodes -subj /CN=lnd-leaf`
and `openssl x509 -req -CA lnd-ca.pem -CAkey lnd-ca-key.pem -days 36500` with
those extensions.
