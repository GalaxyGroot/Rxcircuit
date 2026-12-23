#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Regenerate the expected outputs of tests/corpus/*.test from real tclsh binaries.

Each case runs under tclsh 8.5 and tclsh 9.0 (the 8.6 oracle is not installed here).
Header flags pick the oracle when they disagree:
  [v85] use 8.5, [v90] use 9.0, [manual] keep the expected text as written,
  [skip] the case is a known deviation and is not checked by the Rust test.
Without a flag, agreeing results are taken; disagreements keep 8.5 and are reported.

usage: gen.py [TCLSH85] [TCLSH90]
"""
import os, re, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
CORPUS = os.path.join(HERE, "..", "corpus")
T85 = sys.argv[1] if len(sys.argv) > 1 else "/usr/bin/tclsh8.5"
T90 = sys.argv[2] if len(sys.argv) > 2 else "/opt/homebrew/bin/tclsh9.0"
DRIVER = os.path.join(HERE, "driver.tcl")

def parse(text):
    cases = []
    cur = None
    mode = None
    for line in text.split("\n"):
        if line.startswith("### "):
            if cur: cases.append(cur)
            cur = {"head": line[4:], "script": [], "expect": []}
            mode = "s"
        elif line == ">>>" and cur is not None and mode == "s":
            mode = "e"
        elif cur is not None:
            cur["script" if mode == "s" else "expect"].append(line)
    if cur: cases.append(cur)
    for c in cases:
        while c["expect"] and c["expect"][-1] == "":
            c["expect"].pop()
    return cases

def run(tclsh, script):
    with tempfile.TemporaryDirectory() as d:
        p = os.path.join(d, "case.tcl")
        with open(p, "w", encoding="utf-8") as f:
            f.write(script)
        r = subprocess.run([tclsh, DRIVER, p], capture_output=True, cwd=d, timeout=30)
        out = (r.stdout + r.stderr).decode("utf-8", "replace")
        return out.replace(d, "<TMP>")

def main():
    diffs = 0
    for fn in sorted(os.listdir(CORPUS)):
        if not fn.endswith(".test"): continue
        path = os.path.join(CORPUS, fn)
        cases = parse(open(path, encoding="utf-8").read())
        out = []
        for c in cases:
            head = c["head"]
            script = "\n".join(c["script"]).rstrip("\n") + "\n"
            flags = set(re.findall(r"\[(\w+)\]", head))
            if "manual" in flags:
                exp = "\n".join(c["expect"])
            else:
                a = run(T85, script)
                b = run(T90, script)
                if "v90" in flags: exp = b
                elif "v85" in flags or a == b: exp = a
                else:
                    exp = a
                    diffs += 1
                    print(f"DIFF {fn}: {head}\n  8.5: {a!r}\n  9.0: {b!r}")
            out.append(f"### {head}\n{script}>>>\n{exp}\n")
        with open(path, "w", encoding="utf-8") as f:
            f.write("\n".join(out))
    print(f"{diffs} unresolved differences")

main()
