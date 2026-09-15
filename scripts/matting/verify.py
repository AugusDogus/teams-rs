"""Compare the exported graphs (onnxruntime CPU) against the official predictor."""
import sys, time
import numpy as np, torch, torch.nn.functional as F
import onnxruntime as ort
from PIL import Image
from sam2.build_sam import build_sam2matting_video_predictor
import export as ex
from export import sine_pe, NUM_MEM, MAX_PTR, HID, MEM_DIM

N = int(sys.argv[1]) if len(sys.argv) > 1 else 12
size = int(sys.argv[2]) if len(sys.argv) > 2 else 1024
out = sys.argv[3] if len(sys.argv) > 3 else f"onnx{size}"
torch.set_num_threads(16)
m = ex.build("configs/sam2matting-sam2.1tiny.yaml", "checkpoints/SAM2Matting-SAM2.1Tiny.pt", size)
FEAT, LOW = ex.FEAT, ex.LOW
state = m.init_state(video_path="demo/video/frames")
state["num_frames"] = N
state["images"] = state["images"][:N]
mask = np.array(Image.open("demo/video/mask.png").convert("L")).astype(np.float32) / 255.0
mask = torch.from_numpy((mask > 0.005).astype(np.float32) * 20 - 10)[None, None]
mask = F.interpolate(mask, size=(LOW, LOW), mode="bilinear", align_corners=False)
# A box and point prompts from the demo mask, as the app builds them: the mask's box widened a little
# (to the edge where it touches), then the median column of the mask's rows at four heights, in video coordinates.
full = (np.array(Image.open("demo/video/mask.png").convert("L")) > 1)
rows = np.nonzero(full.any(axis=1))[0]; cols = np.nonzero(full.any(axis=0))[0]
fh, fw = full.shape
mx, my = 0.04 * fw, 0.04 * fh
box = [0. if cols[0] == 0 else max(cols[0] - mx, 0.), 0. if rows[0] == 0 else max(rows[0] - my, 0.),
       fw if cols[-1] + 1 == fw else min(cols[-1] + 1 + mx, fw), fh if rows[-1] + 1 == fh else min(rows[-1] + 1 + my, fh)]
clicks = []
for frac in [0.2, 0.45, 0.65, 0.85]:
    y = rows[0] + int((rows[-1] - rows[0]) * frac)
    xs = np.nonzero(full[y])[0]
    if len(xs):
        clicks.append([float(xs[len(xs) // 2]) + 0.5, float(y) + 0.5])
pts = [[box[0], box[1]], [box[2], box[3]]] + clicks
labels = [2, 3] + [1] * len(clicks)
while len(pts) < 6:
    pts.append([0., 0.]); labels.append(-1)
points_video = np.array(pts, np.float32); labels = np.array(labels, np.int32)
vh0, vw0 = state["video_height"], state["video_width"]
point_coords = (points_video * np.array([size / vw0, size / vh0], np.float32))[None].astype(np.float32)  # [1,6,2] in model space
point_labels = labels[None]
ref = {}
t0 = time.time()
with torch.inference_mode():
    m.add_new_points_or_box(inference_state=state, frame_idx=0, obj_id=1, points=points_video[labels == 1], labels=labels[labels == 1], box=np.array(box, np.float32))
    for fi, _, _, alpha, _ in m.propagate_in_video(state):
        ref[fi] = alpha.float().numpy()
print("reference %d frames in %.1fs" % (len(ref), time.time() - t0))
images = state["images"].float().numpy()
print("images", images.shape, images.dtype)

so = ort.SessionOptions()
enc = ort.InferenceSession(f"{out}/encoder.onnx", so, providers=["CPUExecutionProvider"])
init = ort.InferenceSession(f"{out}/init.onnx", so, providers=["CPUExecutionProvider"])
step = ort.InferenceSession(f"{out}/step.onnx", so, providers=["CPUExecutionProvider"])

def feats(i):
    f0, f1, f2 = enc.run(None, {"image": images[i:i+1]})
    return f0, f1, f2

vh, vw = state["video_height"], state["video_width"]
def to_video(alpha):
    return F.interpolate(torch.from_numpy(alpha), size=(vh, vw), mode="bilinear", align_corners=False).squeeze(0).numpy()

mem = {}   # frame -> (maskmem, obj_ptr)
t0 = time.time()
f0, f1, f2 = feats(0)
maskmem, obj_ptr, score0, alpha = init.run(None, {"feat0": f0, "feat1": f1, "feat2": f2, "image": images[0:1], "point_coords": point_coords, "point_labels": point_labels})
mem[0] = (maskmem, obj_ptr); alpha_init = alpha
errs = []
a = to_video(alpha); d = np.abs(a - ref[0]); errs.append((0, d.mean(), d.max(), (d > 0.05).sum()))
od = state["output_dict_per_obj"][0]["cond_frame_outputs"][0]
print("frame 0 maskmem max err %.2e obj_ptr max err %.2e" % (np.abs(od["maskmem_features"].float().numpy() - maskmem).max(), np.abs(od["obj_ptr"].float().numpy() - obj_ptr).max()))
for t in range(1, N):
    f0, f1, f2 = feats(t)
    mem_feats = np.zeros((NUM_MEM, MEM_DIM, FEAT, FEAT), np.float32); mem_idx = np.zeros(NUM_MEM, np.int64); mem_valid = np.zeros(NUM_MEM, np.float32)
    mem_feats[0] = mem[0][0][0]; mem_idx[0] = NUM_MEM - 1; mem_valid[0] = 1
    slot = 1
    for d_ in range(1, NUM_MEM):
        prev = t - d_
        if prev >= 1:
            mem_feats[slot] = mem[prev][0][0]; mem_idx[slot] = d_ - 1; mem_valid[slot] = 1; slot += 1
    ptrs = np.zeros((MAX_PTR, HID), np.float32); pos = np.zeros(MAX_PTR, np.float32); ptr_valid = np.zeros(MAX_PTR, np.float32)
    ptrs[0] = mem[0][1][0]; pos[0] = t; ptr_valid[0] = 1
    slot = 1
    for d_ in range(1, MAX_PTR):
        prev = t - d_
        if prev >= 1:
            ptrs[slot] = mem[prev][1][0]; pos[slot] = d_; ptr_valid[slot] = 1; slot += 1
    pe = sine_pe(pos / (MAX_PTR - 1))
    maskmem, obj_ptr, score, alpha = step.run(None, {
        "feat0": f0, "feat1": f1, "feat2": f2, "image": images[t:t+1],
        "mem_feats": mem_feats, "mem_tpos_idx": mem_idx, "mem_valid": mem_valid,
        "obj_ptrs": ptrs, "obj_pos_pe": pe, "ptr_valid": ptr_valid})
    mem[t] = (maskmem, obj_ptr)
    a = to_video(alpha); d = np.abs(a - ref[t]); errs.append((t, d.mean(), d.max(), (d > 0.05).sum()))
    od = state["output_dict_per_obj"][0]["non_cond_frame_outputs"][t]
    print("frame %d maskmem max err %.2e obj_ptr max err %.2e score %.3f vs %.3f" % (t, np.abs(od["maskmem_features"].float().numpy() - maskmem).max(), np.abs(od["obj_ptr"].float().numpy() - obj_ptr).max(), od["object_score_logits"].item(), score.item()))
print("onnx %d frames in %.1fs" % (N, time.time() - t0))
for t, mae, mx, n in errs:
    print("frame %3d  alpha MAE %.2e  max %.2e  pixels>0.05: %d of %d" % (t, mae, mx, n, vh * vw))
np.savez(f"{out}/fixture.npz", image0=images[0:1], image1=images[1:2], point_coords=point_coords, point_labels=point_labels, alpha0=ref[0], alpha1=ref[1])
point_labels.astype(np.int32).tofile(f"{out}/point_labels.i32")
for name, arr in [("image0", images[0:1]), ("image1", images[1:2]), ("point_coords", point_coords), ("alpha0_512", alpha_init)]:
    np.ascontiguousarray(arr, dtype=np.float32).tofile(f"{out}/{name}.f32")
np.save(f"{out}/alpha_video.npy", np.stack([ref[t] for t in range(N)]))
for t in range(N):
    np.ascontiguousarray(images[t:t+1], dtype=np.float32).tofile(f"{out}/seq_image{t}.f32")
