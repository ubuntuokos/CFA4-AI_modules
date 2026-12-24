#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Runs a command in a fresh user+network namespace (no external network, only a loopback that is
# brought up) under `strace -f` and fails if the command or any child process attempts a socket
# call towards a non-loopback address (plan AC-04, AC-10; deferred-physical-tests: "kimenő
# forgalom kikényszerítése").
#   scripts/dev/check-egress.sh [--keep-log FILE] -- COMMAND [ARG...]
# Exit codes: 0 = no non-loopback attempt; 1 = at least one attempt (listed on stderr);
# 2 = usage error; 3 = the check cannot run here (no unshare/strace/python3 or user namespaces are
# refused) - this is NOT a pass. The command's own exit status is printed, not returned: the
# question asked is only "did it try to leave the machine".
# Observation, not enforcement: it proves what one run attempted. The namespace is what makes an
# attempt harmless here; it is not applied to the editor's real runs.
set -uo pipefail

keep=""
while [ $# -gt 0 ]; do
  case "$1" in
    --keep-log) keep="${2:-}"; [ -n "$keep" ] || { echo "--keep-log needs a file" >&2; exit 2; }; shift 2 ;;
    --) shift; break ;;
    *) echo "usage: $0 [--keep-log FILE] -- COMMAND [ARG...]" >&2; exit 2 ;;
  esac
done
[ $# -gt 0 ] || { echo "usage: $0 [--keep-log FILE] -- COMMAND [ARG...]" >&2; exit 2; }

for tool in unshare strace python3; do
  command -v "$tool" >/dev/null 2>&1 || { echo "check-egress: '$tool' is missing; the check cannot run" >&2; exit 3; }
done
unshare -rn true 2>/dev/null || { echo "check-egress: user+network namespaces are not allowed here; the check cannot run" >&2; exit 3; }

log="$(mktemp)"
trap 'rm -f "$log"' EXIT

# Inside the namespace: bring `lo` up (SIOCSIFFLAGS; no iproute2 needed), then exec strace.
unshare -rn python3 -I -c '
import fcntl, os, socket, struct, sys
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
req = struct.pack("16sH14x", b"lo", 0)
flags = struct.unpack("16sH14x", fcntl.ioctl(s, 0x8913, req))[1]       # SIOCGIFFLAGS
fcntl.ioctl(s, 0x8914, struct.pack("16sH14x", b"lo", flags | 1))     # SIOCSIFFLAGS, IFF_UP
s.close()
os.execvp("strace", ["strace", "-f", "-qq", "-s", "0", "-e", "trace=connect,sendto,sendmsg,sendmmsg,bind", "-o", sys.argv[1], "--"] + sys.argv[2:])
' "$log" "$@"
status=$?

# A line is an attempt when it names an AF_INET/AF_INET6 address that is not loopback.
# AF_UNIX, AF_NETLINK and unspecified-address binds (0.0.0.0 inside the empty namespace) are not egress;
# a bind to ANY address is reported separately because it makes the service reachable from outside.
violations="$(
  grep -E 'sa_family=AF_INET6?' "$log" \
  | grep -v -E 'inet_addr\("127\.[0-9.]+"\)|inet_pton\(AF_INET6, "::1"' \
  | grep -v -E '^[0-9]+ +bind\(.*(inet_addr\("0\.0\.0\.0"\)|inet_pton\(AF_INET6, "::"\))' \
  || true
)"
anybind="$(grep -E '^[0-9]+ +bind\(.*(inet_addr\("0\.0\.0\.0"\)|inet_pton\(AF_INET6, "::"\))' "$log" || true)"

[ -z "$keep" ] || cp "$log" "$keep"
echo "check-egress: command exit status $status" >&2
if [ -n "$anybind" ]; then
  echo "check-egress: WARNING bind to a wildcard address (reachable from outside if the namespace is not empty):" >&2
  printf '%s\n' "$anybind" >&2
fi
if [ -n "$violations" ]; then
  echo "check-egress: FAIL non-loopback socket calls:" >&2
  printf '%s\n' "$violations" >&2
  exit 1
fi
echo "check-egress: OK no non-loopback socket call" >&2
exit 0
