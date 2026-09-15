"""Compare a harness's dumped alpha sequence (seq_alpha{t}.f32 at LOW*2 square) with the official reference."""
import sys, numpy as np, torch, torch.nn.functional as F
out, tag = sys.argv[1], sys.argv[2]
ref = np.load(f"{out}/alpha_video.npy")
N, _, vh, vw = ref.shape
side = int(np.sqrt(np.fromfile(f"{out}/{tag}_alpha0.f32", np.float32).size))
maes, mx, flips = [], [], []
for t in range(N):
    a = np.fromfile(f"{out}/{tag}_alpha{t}.f32", np.float32).reshape(1, 1, side, side)
    a = F.interpolate(torch.from_numpy(a), size=(vh, vw), mode="bilinear", align_corners=False).numpy()[0]
    d = np.abs(a - ref[t]); maes.append(d.mean()); mx.append(d.max()); flips.append((d > 0.1).mean() * 100)
print(f"{tag}: over {N} frames, alpha MAE {np.mean(maes):.2e} (worst {max(maes):.2e}), max {max(mx):.2f}, pixels off by >0.1: {np.mean(flips):.3f}% (worst {max(flips):.3f}%)")
