"""Runs ON the DGX (data-sync tooling, not part of the repos).

For every mirrored file under ~/aits/thuvienso/<share>/<tree>, read the NTFS security descriptor of the
original file on \\\\thuvienso via SMB (READ_CONTROL only — file contents are never read) and write
~/aits/thuvienso-acl/acl.jsonl:

  {"path": "<share>/<tree>/<file>", "owner": "S-1-5-21-...", "allow": [SIDs with read], "deny": [SIDs denied read]}

The file DACL already contains inherited ACEs, so each line is the effective ACL of that file.
Progress -> ~/aits/sync-logs/acl.log, errors -> ~/aits/sync-logs/acl-failures.log
"""
import json
import os
import queue
import threading
import time

from smbclient._io import SMBFileIO, SMBFileTransaction
from smbprotocol.open import SMB2QueryInfoRequest, SMB2QueryInfoResponse
from smbprotocol.security_descriptor import SMB2CreateSDBuffer

HOME = os.path.expanduser("~")
MIRROR = os.path.join(HOME, "aits", "thuvienso")
OUTDIR = os.path.join(HOME, "aits", "thuvienso-acl")
LOGDIR = os.path.join(HOME, "aits", "sync-logs")
WORKERS = 6

READ_CONTROL = 0x00020000
FILE_READ_ATTRIBUTES = 0x00000080
# rights that allow reading file data
READ_BITS = 0x00000001 | 0x80000000 | 0x10000000  # FILE_READ_DATA | GENERIC_READ | GENERIC_ALL
ACCESS_ALLOWED, ACCESS_DENIED = 0x00, 0x01
INHERIT_ONLY = 0x08
OWNER_GROUP_DACL = 0x1 | 0x2 | 0x4

cfg = dict(l.strip().split("=", 1) for l in open(os.path.join(HOME, ".aits", "smb.env")) if "=" in l)
SERVER = cfg["SMB_SERVER"]
AUTH = {"username": cfg["SMB_USER"], "password": cfg["SMB_PASS"]}

os.makedirs(OUTDIR, exist_ok=True)
os.makedirs(LOGDIR, exist_ok=True)
LOG = os.path.join(LOGDIR, "acl.log")
FAIL = os.path.join(LOGDIR, "acl-failures.log")
lock = threading.Lock()
stats = {"listed": 0, "ok": 0, "failed": 0}


def log(msg):
    with lock, open(LOG, "a", encoding="utf-8") as f:
        f.write(time.strftime("%H:%M:%S ") + msg + "\n")


def security_descriptor(unc, cache):
    raw = SMBFileIO(unc, mode="r", desired_access=READ_CONTROL | FILE_READ_ATTRIBUTES, share_access="rwd",
                    connection_cache=cache, **AUTH)
    raw.open()
    try:
        req = SMB2QueryInfoRequest()
        req["info_type"] = 0x03  # SMB2_0_INFO_SECURITY
        req["file_info_class"] = 0
        req["output_buffer_length"] = 65535
        req["additional_information"] = OWNER_GROUP_DACL
        req["file_id"] = raw.fd.file_id

        def recv(request):
            resp = SMB2QueryInfoResponse()
            resp.unpack(raw.fd.connection.receive(request)["data"].get_value())
            return resp["buffer"].get_value()

        with SMBFileTransaction(raw) as t:
            t += (req, recv)
        sd = SMB2CreateSDBuffer()
        sd.unpack(t.results[0])
        return sd
    finally:
        raw.close()


def parse(sd):
    owner = sd.get_owner()
    owner = str(owner) if owner is not None else None
    dacl = sd.get_dacl()
    if dacl is None:  # NULL DACL = everyone has full access
        return owner, ["S-1-1-0"], []
    allow, deny = set(), set()
    for ace in dacl["aces"].get_value():
        if isinstance(ace, (bytes, bytearray)):
            continue  # object/callback ACE types: not used on file shares
        if ace["ace_flags"].get_value() & INHERIT_ONLY:
            continue  # applies to children only, not to this file
        if not ace["mask"].get_value() & READ_BITS:
            continue
        sid = str(ace["sid"].get_value())
        t = ace["ace_type"].get_value()
        if t == ACCESS_ALLOWED:
            allow.add(sid)
        elif t == ACCESS_DENIED:
            deny.add(sid)
    return owner, sorted(allow), sorted(deny)


def worker(q, out):
    cache = {}
    while True:
        rel = q.get()
        if rel is None:
            break
        unc = "\\\\" + SERVER + "\\" + rel.replace("/", "\\")
        for attempt in range(3):
            try:
                owner, allow, deny = parse(security_descriptor(unc, cache))
                line = json.dumps({"path": rel, "owner": owner, "allow": allow, "deny": deny}, ensure_ascii=False)
                with lock:
                    out.write(line + "\n")
                    stats["ok"] += 1
                break
            except Exception as e:
                if attempt == 2:
                    with lock:
                        stats["failed"] += 1
                        with open(FAIL, "a", encoding="utf-8") as f:
                            f.write(f"{rel}\t{type(e).__name__}: {str(e)[:120]}\n")
                else:
                    time.sleep(2 * (attempt + 1))
                    cache = {}


def main():
    t0 = time.time()
    tmp = os.path.join(OUTDIR, "acl.jsonl.tmp")
    log("start")
    q = queue.Queue(maxsize=5000)
    with open(tmp, "w", encoding="utf-8") as out:
        threads = [threading.Thread(target=worker, args=(q, out), daemon=True) for _ in range(WORKERS)]
        for t in threads:
            t.start()
        last = time.time()
        for dirpath, _, files in os.walk(MIRROR):
            for name in files:
                if name.endswith(".part"):
                    continue
                q.put(os.path.relpath(os.path.join(dirpath, name), MIRROR).replace(os.sep, "/"))
                stats["listed"] += 1
                if time.time() - last > 30:
                    last = time.time()
                    log(f"listed {stats['listed']} ok {stats['ok']} failed {stats['failed']} in {time.time() - t0:.0f}s")
        for _ in threads:
            q.put(None)
        for t in threads:
            t.join()
    os.replace(tmp, os.path.join(OUTDIR, "acl.jsonl"))
    log(f"DONE listed {stats['listed']} ok {stats['ok']} failed {stats['failed']} in {time.time() - t0:.0f}s")


if __name__ == "__main__":
    main()
