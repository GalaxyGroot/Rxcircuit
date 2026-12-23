#!/usr/bin/env python3
"""refcheck.py - corpus manifest, output normalization and comparison for Rxcircuit parity.

  refcheck.py manifest  <corpus-dir>                 write <corpus-dir>/MANIFEST.tsv
  refcheck.py verify    <corpus-dir>                 check files against MANIFEST.tsv
  refcheck.py normalize <file> [-o out]              print a file with volatile parts masked
  refcheck.py compare   <reference-dir> <candidate-dir> [--json report.json]
                                                     compare two output trees (normalized)

Volatile parts (masked before comparing): the PostScript %%CreationDate, dates in Tcl
`clock format` style (expression parameters), the program
name/version ("XCircuit v3.10 rev 46" -> "<PROGRAM>"), the %%Title path (kept as basename),
and absolute paths of the run directory. Everything else must match byte for byte.

Standard library only; Python 3.8+. Run with -I when pointing it at untrusted trees.
"""
import argparse
import hashlib
import json
import os
import re
import sys

COMPARED = (".ps", ".lps", ".svg", ".spice", ".spiceflat", ".sim", ".simflat", ".pcb", ".tsv", ".txt")
SKIP_NAMES = {"log.txt", "RUN.txt", "exit.txt", "RENDER.txt"}  # environment-dependent; reported, not compared

_RULES = [
    (re.compile(rb"^(%%CreationDate:).*$", re.M), rb"\1 <DATE>"),
    (re.compile(rb"XCircuit v[0-9][^\s\"<]*( rev [0-9A-Za-z.]+)?"), b"<PROGRAM>"),
    (re.compile(rb"Rxcircuit v[0-9][^\s\"<]*"), b"<PROGRAM>"),
    (re.compile(rb"^(%%Title:\s*)(?:.*/)?([^/\r\n]*)$", re.M), rb"\1\2"),
    # Dates in Tcl's default `clock format` style, from expression parameters such as
    # xcclock.ps's (clock format [clock seconds]): "Mon Dec 21 23:10:02 UTC 2026"
    (re.compile(rb"\b(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun) (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)"
                rb" [ 0-3]?\d \d\d:\d\d:\d\d [A-Z]{2,5} \d{4}\b"), b"<DATE>"),
]


def normalize_bytes(data, roots=()):
    for pat, rep in _RULES:
        data = pat.sub(rep, data)
    for root in roots:
        if root:
            data = data.replace(os.fsencode(root), b"<RUNDIR>")
    return data.replace(b"\r\n", b"\n")


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def walk(root):
    for d, dirs, files in os.walk(root):
        dirs[:] = sorted(x for x in dirs if not x.startswith("."))
        for name in sorted(files):
            if not name.startswith("."):
                p = os.path.join(d, name)
                yield os.path.relpath(p, root).replace(os.sep, "/"), p


def cmd_manifest(args):
    root = args.corpus
    rows = [(rel, os.path.getsize(p), sha256(p)) for rel, p in walk(root)
            if rel != "MANIFEST.tsv" and rel.lower().endswith((".ps", ".lps"))]
    with open(os.path.join(root, "MANIFEST.tsv"), "w", encoding="utf-8", newline="\n") as f:
        f.write("# path\tbytes\tsha256\n")
        for r in rows:
            f.write("%s\t%d\t%s\n" % r)
    print("%d files -> %s" % (len(rows), os.path.join(root, "MANIFEST.tsv")))
    return 0


def cmd_verify(args):
    root = args.corpus
    bad = 0
    seen = set()
    with open(os.path.join(root, "MANIFEST.tsv"), encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            rel, size, digest = line.rstrip("\n").split("\t")
            seen.add(rel)
            p = os.path.join(root, rel)
            if not os.path.isfile(p):
                print("missing  " + rel); bad += 1
            elif sha256(p) != digest:
                print("changed  " + rel); bad += 1
    for rel, _ in walk(root):
        if rel.lower().endswith((".ps", ".lps")) and rel not in seen:
            print("unlisted " + rel); bad += 1
    print("ok" if not bad else "%d problem(s)" % bad)
    return 1 if bad else 0


def cmd_normalize(args):
    with open(args.file, "rb") as f:
        data = normalize_bytes(f.read(), [os.path.dirname(os.path.abspath(args.file))])
    if args.o:
        with open(args.o, "wb") as f:
            f.write(data)
    else:
        sys.stdout.buffer.write(data)
    return 0


def first_diff(a, b):
    la, lb = a.split(b"\n"), b.split(b"\n")
    for i, (x, y) in enumerate(zip(la, lb)):
        if x != y:
            return {"line": i + 1, "reference": x[:200].decode("utf-8", "replace"),
                    "candidate": y[:200].decode("utf-8", "replace")}
    return {"line": min(len(la), len(lb)) + 1, "reference": "<length differs>",
            "candidate": "%d vs %d lines" % (len(la), len(lb))}


def cmd_compare(args):
    ref, cand = os.path.abspath(args.reference), os.path.abspath(args.candidate)
    rfiles = {rel: p for rel, p in walk(ref)}
    cfiles = {rel: p for rel, p in walk(cand)}
    report = {"same": [], "different": [], "missing": [], "extra": [], "skipped": []}
    for rel in sorted(set(rfiles) | set(cfiles)):
        name = rel.rsplit("/", 1)[-1]
        if name in SKIP_NAMES or not name.lower().endswith(COMPARED):
            report["skipped"].append(rel)
            continue
        if rel not in cfiles:
            report["missing"].append(rel)
            continue
        if rel not in rfiles:
            report["extra"].append(rel)
            continue
        with open(rfiles[rel], "rb") as f:
            a = normalize_bytes(f.read(), [ref, os.path.dirname(rfiles[rel])])
        with open(cfiles[rel], "rb") as f:
            b = normalize_bytes(f.read(), [cand, os.path.dirname(cfiles[rel])])
        if a == b:
            report["same"].append(rel)
        else:
            report["different"].append(dict(file=rel, **first_diff(a, b)))
    total = len(report["same"]) + len(report["different"]) + len(report["missing"])
    print("same %d / %d   different %d   missing %d   extra %d" % (
        len(report["same"]), total, len(report["different"]),
        len(report["missing"]), len(report["extra"])))
    for d in report["different"][:20]:
        print("  DIFF %s:%d\n    ref:  %s\n    cand: %s" % (
            d["file"], d["line"], d["reference"], d["candidate"]))
    for m in report["missing"][:20]:
        print("  MISSING " + m)
    if args.json:
        with open(args.json, "w", encoding="utf-8") as f:
            json.dump(report, f, indent=1)
    return 0 if not (report["different"] or report["missing"]) else 1


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("manifest"); p.add_argument("corpus"); p.set_defaults(fn=cmd_manifest)
    p = sub.add_parser("verify"); p.add_argument("corpus"); p.set_defaults(fn=cmd_verify)
    p = sub.add_parser("normalize"); p.add_argument("file"); p.add_argument("-o")
    p.set_defaults(fn=cmd_normalize)
    p = sub.add_parser("compare"); p.add_argument("reference"); p.add_argument("candidate")
    p.add_argument("--json"); p.set_defaults(fn=cmd_compare)
    args = ap.parse_args(argv)
    return args.fn(args)


if __name__ == "__main__":
    sys.exit(main())
