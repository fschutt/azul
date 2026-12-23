# The table of a run of run.sh: what was measured, and beside it, marked, what is calculated from it.
import json, os, platform, re, sys

out = sys.argv[1]
lines = [json.loads(line) for line in open(os.path.join(out, "lines.jsonl"))]
parts = [json.loads(line) for line in open(os.path.join(out, "parts.jsonl"))] if os.path.exists(os.path.join(out, "parts.jsonl")) else []


def first(path, name):
    try:
        return next(line.split(":", 1)[1].strip() for line in open(path) if line.startswith(name))
    except (OSError, StopIteration):
        return "unknown"


cores = os.cpu_count()
version = open(os.path.join(out, "version.txt")).read().strip().splitlines()[:1] or ["azproxy"]
print(f"# Pages from memory: {version[0]}\n")
print(f"- Machine: {first('/proc/cpuinfo', 'model name')}, {cores} logical cores, {first('/proc/meminfo', 'MemTotal')} memory, Linux {platform.release()}.")
print(f"- Load of the machine before each run: {min(l['load_before'] for l in lines)} to {max(l['load_before'] for l in lines)} (the one minute mean, which counts the runs before it).")
print("- Client and server on this machine, over the loopback, on cores of their own. TLS 1.3 with X25519 and ML-KEM-768.")
print("- Each connection asks again when it has the whole answer. Requests with the headers of a browser, answers in br.\n")
print("## Measured\n")
print("| What | Bytes | TLS | Server cores | Requests a second | A second and core used | CPU for one, us (own + system) | Mbit/s | p50 / p95 / p99 ms | Memory of the server, MB | What was full |")
print("|---|---|---|---|---|---|---|---|---|---|---|")
for l in lines:
    used = l["server_cores_used"]
    full = "the cores of the server" if used >= 0.93 * l["server_cores"] else "the client, not the server" if l["connections"] > 1 and not l["rate"] else "nothing: it was asked for so many" if l["rate"] else "the way there and back of one request"
    each = round(l["per_second"] / used) if used else 0
    what = l["name"] + (f" ({round(100 * l['resumed'] / max(l['requests'], 1))} % resumed)" if "resumed" in l["name"] else "")
    print(f"| {what} | {l['bytes'] if 'Same' not in l['mode'] else 0} | {'yes' if l['tls'] else 'no'} | {l['server_cores']} | {l['per_second']:,.0f} | {each:,} | {l['user_us_each']} + {l['system_us_each']} | {l['mbit_per_second']:,.0f} | {l['p50_us'] / 1000:.2f} / {l['p95_us'] / 1000:.2f} / {l['p99_us'] / 1000:.2f} | {l['server_mb']:,.0f} | {full} |")
if parts:
    print("\n## The parts of one answer, measured without a socket (us)\n")
    print("| Page | Bytes | TLS: open the request | TLS: seal the answer | HTTP: read the request | Find the page and write the head | System calls (from the table above) |")
    print("|---|---|---|---|---|---|---|")
    for p in parts:
        most = [l for l in lines if l["name"] == f"page {p['path']}" and l["tls"]]
        system = most[0]["system_us_each"] if most else "?"
        print(f"| {p['path']} | {p['answer_bytes']} | {p['tls_open_us']} | {p['tls_seal_us']} | {p['http_us']} | {p['lookup_and_head_us']} | {system} |")
print("\n## Calculated from it, not measured\n")
print("What the CPU time of one answer allows when the cores do nothing else, and the network that it takes. A core of another machine is another core, and more cores never bring all of it.\n")
print("| What | 8 cores | 16 cores | 64 cores | Network for 100,000 a second |")
print("|---|---|---|---|---|")
for name in ["page /1k", "page /12k", "page /200k", "304", "new connection, whole handshake", "new connection, resumed"]:
    found = [l for l in lines if l["name"] == name and l["tls"] and l["user_us_each"] + l["system_us_each"] > 0]
    if not found:
        continue
    l = found[-1]
    each = l["user_us_each"] + l["system_us_each"]
    wire = l["mbit_per_second"] / max(l["per_second"], 1) * 100000 / 1000
    print(f"| {name} | {8e6 / each:,.0f} | {16e6 / each:,.0f} | {64e6 / each:,.0f} | {wire:.1f} Gbit/s |")
