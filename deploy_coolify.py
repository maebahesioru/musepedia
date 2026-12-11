#!/usr/bin/env python3
"""Deploy MusePedia standalone (Space export) to existing Coolify app.
Run on mainpc; API key from first stdin line, never printed."""
import base64, io, json, os, sys, tarfile, time, urllib.request, urllib.error

BASE = "http://192.168.1.73:8000/api/v1"
KEY = sys.stdin.readline().strip()
UUID = "8cpab1v2kwjuuvennrlef5c2"
APP_DIR = os.path.expanduser("~/musepedia-standalone-deploy/app")

def req(method, path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(BASE + path, data=data, method=method,
        headers={"Authorization": f"Bearer {KEY}", "Content-Type": "application/json",
                 "Accept": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=120) as resp:
            txt = resp.read().decode()
            return resp.status, json.loads(txt) if txt else {}
    except urllib.error.HTTPError as e:
        txt = e.read().decode()
        try: return e.code, json.loads(txt)
        except Exception: return e.code, {"raw": txt[:500]}

buf = io.BytesIO()
with tarfile.open(fileobj=buf, mode="w:gz") as tf:
    for root, dirs, files in os.walk(APP_DIR):
        dirs[:] = [d for d in dirs if d not in ("node_modules", ".git", ".data")]
        for f in files:
            if f == "deploy_coolify.py":
                continue
            full = os.path.join(root, f)
            tf.add(full, arcname=os.path.relpath(full, APP_DIR))
b64 = base64.b64encode(buf.getvalue()).decode()
chunks = "\n".join(b64[i:i+100] for i in range(0, len(b64), 100))
dockerfile = f"""FROM oven/bun:1.3.10
WORKDIR /app
COPY <<'EOF_B64' /tmp/app.tgz.b64
{chunks}
EOF_B64
RUN base64 -d /tmp/app.tgz.b64 | tar -xzf - -C /app && rm /tmp/app.tgz.b64
RUN bun install && bun run build:client && mkdir -p /data
ENV PORT=3000 DATA_DIR=/data
VOLUME ["/data"]
EXPOSE 3000
HEALTHCHECK --interval=30s --timeout=5s CMD wget -qO- http://127.0.0.1:3000/healthz || exit 1
CMD ["bun", "run", "server/standalone.ts"]
"""
print("dockerfile bytes:", len(dockerfile))
st, r = req("PATCH", f"/applications/{UUID}", {
    "dockerfile": base64.b64encode(dockerfile.encode()).decode(),
    "ports_exposes": "3000",
    "domains": "http://musepedia.hikamers.app:3000",
})
print("patch:", st, str(r)[:200])
st, r = req("POST", f"/deploy?uuid={UUID}&force=true")
print("deploy:", st, str(r)[:200])
dep = r["deployments"][0]["deployment_uuid"]
for i in range(90):
    time.sleep(10)
    st, d = req("GET", f"/deployments/{dep}")
    status = d.get("status") if isinstance(d, dict) else None
    print("deployment status:", status)
    if status in ("finished", "failed", "cancelled-by-user"):
        break
st, app = req("GET", f"/applications/{UUID}")
print("app status:", app.get("status"), "fqdn:", app.get("fqdn"))
