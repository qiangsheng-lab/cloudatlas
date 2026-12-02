#!/usr/bin/env python3
"""Collect local Linux listener evidence and sign a JSON envelope with an Ed25519 PEM key."""
import argparse
import base64
from datetime import datetime, timezone
import ipaddress
import json
from pathlib import Path
import sys
import uuid


def read_listeners(proc):
    sockets = {}
    complete = True
    for filename in ("tcp", "tcp6", "udp", "udp6"):
        table = proc / "net" / filename
        try:
            lines = table.read_text().splitlines()[1:]
        except FileNotFoundError:
            if filename.endswith("6") and not (proc / "net/if_inet6").exists():
                continue
            complete = False
            continue
        except OSError:
            complete = False
            continue
        for line in lines:
            fields = line.split()
            try:
                if fields[3] != ("0A" if filename.startswith("tcp") else "07"):
                    continue
                address, port = fields[1].split(":")
                packed = b"".join(int(address[i:i+8], 16).to_bytes(4, sys.byteorder)
                                  for i in range(0, len(address), 8))
                number = int(port, 16)
                if number:
                    sockets[fields[9]] = (filename[:3], str(ipaddress.ip_address(packed)), number)
            except (IndexError, ValueError, OverflowError):
                complete = False
    listeners = set()
    seen = set()
    for pid in (p for p in proc.iterdir() if p.name.isdecimal()):
        try:
            fds = list((pid / "fd").iterdir())
        except FileNotFoundError:
            continue
        except OSError:
            complete = False
            continue
        for fd in fds:
            try:
                link = str(fd.readlink())
                if not link.startswith("socket:[") or not link.endswith("]"):
                    continue
                inode = link[8:-1]
                if inode not in sockets:
                    continue
                binary = (pid / "exe").readlink().name.removesuffix(" (deleted)")
                if not binary or binary != binary.strip() or not binary.isprintable() or len(binary.encode()) > 255:
                    complete = False
                    continue
                listeners.add((binary, *sockets[inode], int(pid.name)))
                seen.add(inode)
            except FileNotFoundError:
                continue
            except OSError:
                complete = False
    ordered = sorted(listeners)
    return [dict(zip(("binary", "protocol", "address", "port", "pid"), row))
            for row in ordered[:4096]], complete and seen == sockets.keys() and len(ordered) <= 4096


def main():
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--key", type=Path, required=True, help="Local Ed25519 PEM private key")
    parser.add_argument("--public-key", action="store_true", help="Print enrollment value and exit")
    parser.add_argument("--org", type=uuid.UUID)
    parser.add_argument("--ci", type=uuid.UUID)
    args = parser.parse_args()
    key = serialization.load_pem_private_key(args.key.read_bytes(), password=None)
    if not isinstance(key, Ed25519PrivateKey):
        parser.error("expected an Ed25519 PEM key")
    if args.public_key:
        raw = key.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
        print(base64.b64encode(raw).decode())
        return
    if not args.org or not args.ci:
        parser.error("--org and --ci are required for collection")
    listeners, complete = read_listeners(Path("/proc"))
    report = dict(schema=1, org_id=str(args.org), ci_id=str(args.ci), report_id=str(uuid.uuid4()),
                  observed_at=datetime.now(timezone.utc).isoformat(), complete=complete, listeners=listeners)
    payload = json.dumps(report, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    payload_b64 = base64.b64encode(payload).decode("ascii")
    if len(payload_b64) > 1_000_000:
        parser.error("Encoded report exceeds CloudAtlas's 1,000,000 byte limit")
    signature_b64 = base64.b64encode(key.sign(payload)).decode("ascii")
    print(json.dumps({"payload_b64": payload_b64, "signature_b64": signature_b64}))


if __name__ == "__main__":
    main()
