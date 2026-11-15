# Offline TLS fixtures

`ca.pem` is a test-only CA. `server.der` is a certificate signed by it for
`localhost`, with serverAuth usage and CA:FALSE. `server-key.der` is its **public,
test-only** PKCS#8 private key; never use these credentials outside tests.
Certificates were generated on 2026-11-15 with a ten-year lifetime. The CA private
key was discarded. These fixtures exercise trust rejection, explicit trust and
hostname validation without a public service or API credential.
