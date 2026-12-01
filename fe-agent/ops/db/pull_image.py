"""Download a container image for one platform from a registry (no Docker needed) and write a tarball that
`docker load` accepts. Used to bring images to the offline DGX.

  python pull_image.py postgres:16-bookworm --arch arm64 -o postgres-16.tar
  python pull_image.py qdrant/qdrant:v1.12.4 --arch arm64 -o qdrant.tar
"""
import argparse
import hashlib
import io
import json
import sys
import tarfile
import urllib.request

ACCEPT = ", ".join([
    "application/vnd.oci.image.index.v1+json",
    "application/vnd.docker.distribution.manifest.list.v2+json",
    "application/vnd.oci.image.manifest.v1+json",
    "application/vnd.docker.distribution.manifest.v2+json",
])


def parse(ref):
    name, _, tag = ref.partition(":")
    tag = tag or "latest"
    if "/" not in name:
        name = "library/" + name
    return name, tag


def get(url, token, accept=ACCEPT):
    req = urllib.request.Request(url, headers={"Authorization": f"Bearer {token}", "Accept": accept})
    return urllib.request.urlopen(req, timeout=120)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("image")
    ap.add_argument("--arch", default="arm64")
    ap.add_argument("-o", "--out", required=True)
    a = ap.parse_args()
    name, tag = parse(a.image)
    token = json.load(urllib.request.urlopen(
        f"https://auth.docker.io/token?service=registry.docker.io&scope=repository:{name}:pull", timeout=60))["token"]
    base = f"https://registry-1.docker.io/v2/{name}"
    idx = json.load(get(f"{base}/manifests/{tag}", token))
    if "manifests" in idx:  # multi-arch index
        m = next(m for m in idx["manifests"]
                 if m.get("platform", {}).get("architecture") == a.arch and m.get("platform", {}).get("os") == "linux")
        manifest = json.load(get(f"{base}/manifests/{m['digest']}", token))
    else:
        manifest = idx
    config_digest = manifest["config"]["digest"]
    config = get(f"{base}/blobs/{config_digest}", token).read()
    with tarfile.open(a.out, "w") as out:
        def add(path, data):
            ti = tarfile.TarInfo(path)
            ti.size = len(data)
            out.addfile(ti, io.BytesIO(data))

        cfg_name = config_digest.split(":")[1] + ".json"
        add(cfg_name, config)
        layers = []
        for i, layer in enumerate(manifest["layers"]):
            digest = layer["digest"]
            data = get(f"{base}/blobs/{digest}", token, accept="*/*").read()
            if hashlib.sha256(data).hexdigest() != digest.split(":")[1]:
                sys.exit(f"digest mismatch for layer {digest}")
            path = f"{digest.split(':')[1]}/layer.tar"  # docker load accepts gzip-compressed layer files
            add(path, data)
            layers.append(path)
            print(f"  layer {i + 1}/{len(manifest['layers'])}: {len(data) / 2**20:.1f} MB", flush=True)
        repo = name[len("library/"):] if name.startswith("library/") else name
        add("manifest.json", json.dumps([{"Config": cfg_name, "RepoTags": [f"{repo}:{tag}"], "Layers": layers}]).encode())
    print(f"wrote {a.out}")


if __name__ == "__main__":
    main()
