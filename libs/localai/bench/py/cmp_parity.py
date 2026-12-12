#!/usr/bin/env python3
"""cmp_parity.py <llama ref.json> <candle out.json> [min_lead]: how many of the first tokens of each prompt are the same.

Trailing end tokens (151645, 151643) are dropped from both sides before comparing. Exit 1 when a prompt differs within its first
`min_lead` tokens (default 12) or when a prompt's tokenization differs from the reference tokenizer's.
"""
import json, sys
END = {151645, 151643}
ref = json.load(open(sys.argv[1], encoding="utf-8"))
mine = json.load(open(sys.argv[2], encoding="utf-8"))
min_lead = int(sys.argv[3]) if len(sys.argv) > 3 else 12
def clean(ids):
    ids = list(ids)
    while ids and ids[-1] in END:
        ids.pop()
    return ids
bad = 0
total_equal = total = 0
for r, m in zip(ref["results"], mine["results"]):
    assert r["name"] == m["name"], (r["name"], m["name"])
    a, b = clean(r["ids"]), clean(m["ids"])
    lead = 0
    while lead < min(len(a), len(b)) and a[lead] == b[lead]:
        lead += 1
    full = a == b
    total += 1
    total_equal += full
    need = min(min_lead, len(a), len(b))
    flag = "" if lead >= need and m.get("prompt_ids_equal", True) else "   <-- DIFFERS"
    if flag:
        bad += 1
    print(f"{r['name']:>14}  prompt {m.get('prompt_tokens', 0):>5} tokens  tokenization {'same' if m.get('prompt_ids_equal', True) else 'DIFFERENT'}  lead {lead:>3} of {len(a):>3}/{len(b):>3}  {'identical' if full else 'differs at ' + str(lead)}{flag}")
    if not full and lead < min(len(a), len(b)):
        print(f"{'':>14}  llama {a[max(0, lead - 2):lead + 4]}  candle {b[max(0, lead - 2):lead + 4]}")
print(f"PARITY {mine['model'].split('/')[-1]} {mine.get('extra', '')}: {total_equal}/{total} prompts identical over {ref['n_new']} tokens, {total - bad}/{total} equal for at least {min_lead} tokens")
sys.exit(1 if bad else 0)
