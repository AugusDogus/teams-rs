#!/usr/bin/env python3
"""How much the alpha changes frame to frame in a TEAMS_MATTING_DUMP
directory written with TEAMS_MATTING_DUMP_EVERY=1: the mean absolute change
over all pixels, over the edge band (alpha between 0.05 and 0.95 in either
frame), and how many pixels cross 0.5, each averaged over the sequence.

    scripts/matting/flicker.py <dump dir> [<dump dir>...]
"""
import glob
import os
import sys

import numpy as np


def read_pgm(path):
    with open(path, "rb") as f:
        assert f.readline().strip() == b"P5"
        w, h = map(int, f.readline().split())
        assert int(f.readline()) == 255
        return np.frombuffer(f.read(), dtype=np.uint8).reshape(h, w).astype(np.float32) / 255.0


def score(dump):
    alphas = [read_pgm(p) for p in sorted(glob.glob(os.path.join(dump, "alpha*.pgm")))]
    if len(alphas) < 2:
        print(f"{dump}: {len(alphas)} alphas, nothing to compare")
        return
    total, edge, flips, edge_px = [], [], [], []
    for a, b in zip(alphas, alphas[1:]):
        d = np.abs(b - a)
        band = ((a > 0.05) & (a < 0.95)) | ((b > 0.05) & (b < 0.95))
        total.append(d.mean())
        edge.append(d[band].mean() if band.any() else 0.0)
        edge_px.append(band.mean())
        flips.append(((a > 0.5) != (b > 0.5)).mean())
    n = alphas[0].size
    print(f"{dump}: {len(alphas)} alphas of {alphas[0].shape[1]}x{alphas[0].shape[0]}")
    print(f"  mean |change| over all pixels     {np.mean(total):.4f}")
    print(f"  mean |change| in the edge band    {np.mean(edge):.4f}  (band is {np.mean(edge_px) * 100:.1f}% of pixels)")
    print(f"  pixels crossing 0.5 per frame     {np.mean(flips) * n:.0f}  ({np.mean(flips) * 100:.2f}%)")


if __name__ == "__main__":
    for d in sys.argv[1:]:
        score(d)
