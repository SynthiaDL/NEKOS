#!/usr/bin/env bash
set -euo pipefail
umask 077

die() {
  echo "error: $*" >&2
  exit 2
}

ip=${1:?Usage: web-cert.sh IPv4 [directory]}
dir=${2:-.nekos/mobile}
while [[ "$dir" == */ && "$dir" != "/" ]]; do
  dir="${dir%/}"
done
[[ -n "$dir" ]] || die "directory must not be empty"

IFS='.' read -r o1 o2 o3 o4 extra <<<"$ip"
if [[ -n "${extra:-}" || "$ip" != "${o1:-}.${o2:-}.${o3:-}.${o4:-}" ]]; then
  die "invalid IPv4 address: $ip"
fi
for oct in "$o1" "$o2" "$o3" "$o4"; do
  [[ "$oct" =~ ^(0|[1-9][0-9]*)$ ]] && (( oct >= 0 && oct <= 255 )) || die "invalid IPv4 address: $ip"
done
if ! (( o1 == 10 || o1 == 127 || (o1 == 192 && o2 == 168) || (o1 == 172 && o2 >= 16 && o2 <= 31) )); then
  die "expected a private IPv4 address or loopback: $ip"
fi

if [[ "$dir" != /* ]]; then
  prefix=""
  IFS='/' read -r -a parts <<<"$dir"
  for part in "${parts[@]}"; do
    [[ -n "$part" ]] || continue
    prefix="${prefix:+$prefix/}$part"
    [[ ! -L "$prefix" ]] || die "use a dedicated real directory (symlink rejected): $prefix"
  done
else
  [[ ! -L "$dir" ]] || die "use a dedicated real directory (symlink rejected): $dir"
fi

mkdir -p -- "$dir"
[[ ! -L "$dir" && -d "$dir" ]] || die "use a dedicated real directory: $dir"
cd -- "$dir"
chmod 700 .

shopt -s nullglob dotglob
for item in *; do
  [[ ! -L "$item" && -f "$item" ]] || die "use a dedicated certificate directory (unexpected entry): $item"
  case "$item" in
    root-key.pem|root.crt|root.srl|server-key.pem|server.csr|server.ext|server.pem) ;;
    *) die "use a dedicated certificate directory (unexpected file): $item" ;;
  esac
done
shopt -u nullglob dotglob

if [[ ! -e root-key.pem && ! -e root.crt ]]; then
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:secp384r1 -nodes \
    -keyout root-key.pem -out root.crt -days 3650 -sha384 -subj '/CN=NEKOS Home Root' \
    -addext basicConstraints=critical,CA:TRUE,pathlen:0 -addext keyUsage=critical,keyCertSign,cRLSign
fi
[[ -s root-key.pem && -s root.crt ]] || die "incomplete root certificate pair"

printf '%s\n' \
  "subjectAltName=IP:$ip" \
  'basicConstraints=critical,CA:FALSE' \
  'keyUsage=critical,digitalSignature' \
  'extendedKeyUsage=serverAuth' >server.ext
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:secp384r1 -nodes \
  -keyout server-key.pem -out server.csr -sha384 -subj '/CN=NEKOS'
openssl x509 -req -in server.csr -CA root.crt -CAkey root-key.pem -CAcreateserial \
  -days 365 -sha384 -extfile server.ext -out server.pem
openssl verify -CAfile root.crt -purpose sslserver -verify_ip "$ip" server.pem
echo "Install ONLY $PWD/root.crt on the device you use to play"
