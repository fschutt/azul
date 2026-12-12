"""A llama.cpp llama-server as the measuring instrument for GGUF models: yes/no probabilities and text generation.

llama.cpp is a C++ program: here it is only an instrument, the product does not use it. The prompt is ChatML with an
empty think block (Qwen3 non-thinking mode), sent to /completion so that no chat-template feature is needed.
"""
import json, math, os, subprocess, time, urllib.request

class Llama:
    def __init__(self, server_bin, gguf, threads=4, ctx=8192, port=8081, extra=()):
        env = dict(os.environ)
        env["LD_LIBRARY_PATH"] = os.path.dirname(server_bin) + ":" + env.get("LD_LIBRARY_PATH", "")
        self.port = port
        self.proc = subprocess.Popen([server_bin, "-m", gguf, "-c", str(ctx), "-t", str(threads), "--port", str(port), "--parallel", "1", "--no-webui", *extra],
                                     stdout=subprocess.DEVNULL, stderr=open(f"llama-server-{port}.log", "w"), env=env)
        for _ in range(600):
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=2) as r:
                    if json.load(r).get("status") == "ok":
                        return
            except Exception:
                time.sleep(1)
        raise RuntimeError("llama-server did not come up; see llama-server-%d.log" % port)

    def close(self):
        self.proc.terminate()

    def _post(self, body):
        req = urllib.request.Request(f"http://127.0.0.1:{self.port}/completion", json.dumps(body).encode(), {"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=3600) as r:
            return json.load(r)

    @staticmethod
    def chatml(system, user):
        return f"<|im_start|>system\n{system}<|im_end|>\n<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"

    def yes_prob(self, prefix, question):
        """p(yes) from the first generated token. `prefix` (the mail) is shared by all questions, so it is cached."""
        prompt = self.chatml("You sort email. Answer with one word: yes or no.", f"{prefix}\n\nQuestion: {question}\nAnswer yes or no.")
        r = self._post({"prompt": prompt, "n_predict": 1, "n_probs": 20, "temperature": 0, "cache_prompt": True})
        items = r.get("completion_probabilities") or []
        if not items:
            return None
        first = items[0]
        tops = first.get("top_logprobs") or [{"token": p.get("tok_str", ""), "logprob": math.log(max(p.get("prob", 1e-12), 1e-12))} for p in first.get("probs", [])]
        lp = {"yes": None, "no": None}
        for t in tops:
            k = t["token"].strip().lower()
            if k in lp and lp[k] is None:
                lp[k] = t["logprob"]
        if lp["yes"] is None and lp["no"] is None:
            return None
        y = lp["yes"] if lp["yes"] is not None else -30.0
        n = lp["no"] if lp["no"] is not None else -30.0
        m = max(y, n)
        return math.exp(y - m) / (math.exp(y - m) + math.exp(n - m))

    def generate(self, system, user, max_tokens=400):
        t = time.time()
        r = self._post({"prompt": self.chatml(system, user), "n_predict": max_tokens, "temperature": 0, "cache_prompt": False, "repeat_penalty": 1.05})
        return r["content"].strip(), r.get("timings", {}), time.time() - t
