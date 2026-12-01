"""Runs ON the DGX: mirror document files from \\\\thuvienso shares into ~/aits/thuvienso, keeping the tree.

* SMB credentials from ~/.aits/smb.env (mode 600). Copies raw bytes only; never parses or prints contents.
* Incremental: a file is skipped when the local copy has the same size and mtime as the share.
* Progress -> ~/aits/sync-logs/mirror.log, failures -> ~/aits/sync-logs/mirror-failures.log
"""
import os
import queue
import threading
import time

import smbclient

HOME = os.path.expanduser("~")
DEST = os.path.join(HOME, "aits", "thuvienso")
LOGDIR = os.path.join(HOME, "aits", "sync-logs")
SHARES = [
    "1. HUONG DAN - THONG TIN CHUNG",
    "2. VAN BAN QUAN LY CHUNG",
    "3. HE THONG ISO - HDVHKT",
    "4. KHOI KD-PTSP",
    "7. KHOI VHKT - DVKH",
    "10. DANG UY - CONG DOAN - DOAN THANH NIEN - BAN CHQS",
]
EXTS = {".pdf", ".docx", ".xlsx", ".pptx", ".doc", ".xls", ".msg"}
WORKERS = 6

os.makedirs(LOGDIR, exist_ok=True)
LOG = os.path.join(LOGDIR, "mirror.log")
FAIL = os.path.join(LOGDIR, "mirror-failures.log")
lock = threading.Lock()
stats = {"listed": 0, "copied": 0, "skipped": 0, "failed": 0, "bytes": 0, "dir_errors": 0}

cfg = dict(l.strip().split("=", 1) for l in open(os.path.join(HOME, ".aits", "smb.env")) if "=" in l)
SERVER = cfg["SMB_SERVER"]
# One SMB connection per thread (connection_cache): a shared connection runs out of SMB credits
# when several threads stream large files at once.
AUTH = {"username": cfg["SMB_USER"], "password": cfg["SMB_PASS"]}


def retry(fn, tries=4):
    for i in range(tries):
        try:
            return fn()
        except Exception:
            if i == tries - 1:
                raise
            time.sleep(2 * (i + 1))


def log(msg):
    with lock, open(LOG, "a", encoding="utf-8") as f:
        f.write(time.strftime("%H:%M:%S ") + msg + "\n")


def fail(rel, err):
    with lock:
        stats["failed"] += 1
        with open(FAIL, "a", encoding="utf-8") as f:
            f.write(f"{rel}\t{err}\n")


def walk():
    cache = {}
    for share in SHARES:
        root = "\\\\" + SERVER + "\\" + share
        stack = [""]
        while stack:
            rel_dir = stack.pop()
            unc = root + ("\\" + rel_dir.replace("/", "\\") if rel_dir else "")
            try:
                entries = retry(lambda: list(smbclient.scandir(unc, connection_cache=cache, **AUTH)))
            except Exception as e:
                with lock:
                    stats["dir_errors"] += 1
                fail(f"{share}/{rel_dir}/", f"DIR {type(e).__name__}")
                continue
            for e in entries:
                rel = f"{rel_dir}/{e.name}" if rel_dir else e.name
                try:
                    if e.is_dir():
                        stack.append(rel)
                    elif os.path.splitext(e.name)[1].lower() in EXTS:
                        st = e.stat()
                        yield share, rel, st.st_size, st.st_mtime
                except Exception as ex:
                    fail(f"{share}/{rel}", f"STAT {type(ex).__name__}")


def copy_one(unc, tmp, cache):
    with smbclient.open_file(unc, mode="rb", connection_cache=cache, **AUTH) as src, open(tmp, "wb") as dst:
        while True:
            b = src.read(1 << 20)
            if not b:
                break
            dst.write(b)


def worker(q):
    cache = {}
    while True:
        item = q.get()
        if item is None:
            break
        share, rel, size, mtime = item
        local = os.path.join(DEST, share, *rel.split("/"))
        unc = "\\\\" + SERVER + "\\" + share + "\\" + rel.replace("/", "\\")
        try:
            try:
                st = os.stat(local)
                if st.st_size == size and int(st.st_mtime) == int(mtime):
                    with lock:
                        stats["skipped"] += 1
                    continue
            except FileNotFoundError:
                pass
            os.makedirs(os.path.dirname(local), exist_ok=True)
            tmp = local + ".part"
            retry(lambda: copy_one(unc, tmp, cache))
            os.utime(tmp, (mtime, mtime))
            os.replace(tmp, local)
            with lock:
                stats["copied"] += 1
                stats["bytes"] += size
        except Exception as e:
            fail(f"{share}/{rel}", f"COPY {type(e).__name__}: {str(e)[:100]}")
        finally:
            q.task_done()


def main():
    t0 = time.time()
    log(f"start: {len(SHARES)} shares -> {DEST}")
    q = queue.Queue(maxsize=5000)
    threads = [threading.Thread(target=worker, args=(q,), daemon=True) for _ in range(WORKERS)]
    for t in threads:
        t.start()

    def reporter():
        while True:
            time.sleep(30)
            with lock:
                s = dict(stats)
            log(f"listed {s['listed']} copied {s['copied']} skipped {s['skipped']} failed {s['failed']} "
                f"{s['bytes'] / 2**30:.2f} GiB in {time.time() - t0:.0f}s")

    threading.Thread(target=reporter, daemon=True).start()
    for item in walk():
        with lock:
            stats["listed"] += 1
        q.put(item)
    for _ in threads:
        q.put(None)
    for t in threads:
        t.join()
    s = stats
    log(f"DONE listed {s['listed']} copied {s['copied']} skipped {s['skipped']} failed {s['failed']} "
        f"(dir errors {s['dir_errors']}) {s['bytes'] / 2**30:.2f} GiB in {time.time() - t0:.0f}s")


if __name__ == "__main__":
    main()
