"""Runs ON the DGX (data tooling, stdlib only): embed exported chunks with BGE-M3 and store them in Qdrant —
vectors never cross the VPN.

  python3 embed_qdrant.py ~/aits/db/export/chunks.jsonl.gz

Input: JSONL(.gz) from `aic export-chunks` — {id, chunk_id, media_id, tenant_id, text, acl_mode, allow, deny}.
Collection `chunks` (created if missing, same layout as ai-core `aic_rag::qdrant`): 1024-d cosine, float32 on
disk, int8 scalar quantisation in RAM, HNSW m=32/ef_construct=256, keyword payload indexes.
Resumable: re-upserting a point is idempotent; progress (contiguous lines done) in <input>.progress.
Env: EMBED_URL (http://127.0.0.1:8010/v1/embeddings), EMBED_MODEL (bge-m3), QDRANT_URL (http://127.0.0.1:6333),
COLLECTION (chunks), BATCH (64), WORKERS (6). QDRANT_API_KEY from ~/.aits/db.env.
"""
import gzip
import json
import os
import sys
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor

HOME = os.path.expanduser("~")
cfg = dict(l.strip().split("=", 1) for l in open(os.path.join(HOME, ".aits", "db.env")) if "=" in l)
QKEY = cfg["QDRANT_API_KEY"]
EMBED_URL = os.environ.get("EMBED_URL", "http://127.0.0.1:8010/v1/embeddings")
EMBED_MODEL = os.environ.get("EMBED_MODEL", "bge-m3")
QDRANT = os.environ.get("QDRANT_URL", "http://127.0.0.1:6333")
COLL = os.environ.get("COLLECTION", "chunks")
BATCH = int(os.environ.get("BATCH", "64"))
WORKERS = int(os.environ.get("WORKERS", "6"))
MAX_CHARS = 12000


def http(method, url, body=None, headers=None, timeout=300):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(url, data=data, method=method, headers={"content-type": "application/json", **(headers or {})})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read() or b"null")


def q(method, path, body=None):
    return http(method, f"{QDRANT}/collections/{COLL}{path}", body, {"api-key": QKEY})


def ensure_collection():
    try:
        q("GET", "")
        return
    except urllib.error.HTTPError as e:
        if e.code != 404:
            raise
    q("PUT", "", {
        "vectors": {"size": 1024, "distance": "Cosine", "on_disk": True},
        "hnsw_config": {"m": 32, "ef_construct": 256},
        "quantization_config": {"scalar": {"type": "int8", "always_ram": True}},
        "on_disk_payload": True,
    })
    for field in ["tenant_id", "media_id", "acl_mode", "allow", "deny"]:
        q("PUT", "/index?wait=true", {"field_name": field, "field_schema": "keyword"})


def embed(texts):
    for attempt in range(5):
        try:
            r = http("POST", EMBED_URL, {"model": EMBED_MODEL, "input": texts})
            return [d["embedding"] for d in sorted(r["data"], key=lambda d: d["index"])]
        except Exception:
            if attempt == 4:
                raise
            time.sleep(3 * (attempt + 1))


def process(batch):
    vectors = embed([b["text"][:MAX_CHARS] for b in batch])
    points = [{
        "id": b["id"],
        "vector": v,
        "payload": {"chunk_id": b["chunk_id"], "media_id": b["media_id"], "tenant_id": b["tenant_id"],
                    "acl_mode": b.get("acl_mode", "open"), "allow": b.get("allow", []), "deny": b.get("deny", [])},
    } for b, v in zip(batch, vectors)]
    for attempt in range(5):
        try:
            q("PUT", "/points?wait=false", {"points": points})
            return len(points)
        except Exception:
            if attempt == 4:
                raise
            time.sleep(3 * (attempt + 1))


def main():
    path = sys.argv[1]
    progress_file = path + ".progress"
    start = int(open(progress_file).read().strip()) if os.path.exists(progress_file) else 0
    ensure_collection()
    opener = gzip.open if path.endswith(".gz") else open
    t0 = time.time()
    lock = threading.Lock()
    done_batches = {}          # batch index -> lines
    next_commit = [0]          # first batch index not yet contiguous-committed
    committed = [start]
    total = [start]

    def record(idx, n):
        with lock:
            done_batches[idx] = n
            while next_commit[0] in done_batches:
                committed[0] += done_batches.pop(next_commit[0])
                next_commit[0] += 1
            with open(progress_file, "w") as f:
                f.write(str(committed[0]))

    print(f"start at line {start}", flush=True)
    with opener(path, "rt", encoding="utf-8") as f, ThreadPoolExecutor(WORKERS) as pool:
        for _ in range(start):
            next(f)
        pending = []
        idx = 0
        batch = []
        last = time.time()
        for line in f:
            batch.append(json.loads(line))
            if len(batch) == BATCH:
                i = idx
                pending.append(pool.submit(lambda b=batch, i=i: record(i, process(b))))
                idx += 1
                total[0] += len(batch)
                batch = []
                # bound in-flight work
                if len(pending) >= WORKERS * 4:
                    pending.pop(0).result()
                if time.time() - last > 30:
                    last = time.time()
                    rate = (committed[0] - start) / max(1, time.time() - t0)
                    print(f"{time.strftime('%H:%M:%S')} committed {committed[0]} read {total[0]} ({rate:.0f} chunks/s)", flush=True)
        if batch:
            i = idx
            pending.append(pool.submit(lambda b=batch, i=i: record(i, process(b))))
            total[0] += len(batch)
        for p in pending:
            p.result()
    q("POST", "/points/count", {"exact": True})
    info = q("GET", "")["result"]
    print(f"DONE committed {committed[0]} lines in {time.time() - t0:.0f}s; collection points={info.get('points_count')} status={info.get('status')}", flush=True)


if __name__ == "__main__":
    main()
