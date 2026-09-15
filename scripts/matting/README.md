# The camera matting's model files

The client's camera backgrounds run [SAM2Matting](https://github.com/FudanCVL/SAM2Matting)
(Fudan CVL, ECCV 2026), SAM2.1-Tiny variant, as four ONNX graphs exported
by the scripts here from the authors' PyTorch checkpoint, tracked with
[SAMURAI](https://github.com/yangchris11/samurai)'s motion-aware candidate
choice and memory admission (Yang et al., Apache-2.0; its `sam2_base.py` and
`kalman_filter.py` are kept under `samurai/` for the reference run). The export is a
one-off: nothing here runs at build time or ships in the binary. The app
downloads the resulting files on first use (see `crates/matting/src/pack.rs`
for the release they are published under and their hashes).

The checkpoint and weights are CC BY-NC-SA 4.0 (non-commercial); the export
inherits that licence, which the user accepts in the app before the download.

## Export

```sh
git clone https://github.com/FudanCVL/SAM2Matting.git && cd SAM2Matting
curl -L -o checkpoints/SAM2Matting-SAM2.1Tiny.pt \
  https://huggingface.co/FudanCVL/SAM2Matting/resolve/main/checkpoints/SAM2Matting-SAM2.1Tiny.pt
uv venv --python 3.11 .venv
VIRTUAL_ENV=.venv uv pip install --index-url https://download.pytorch.org/whl/cpu torch==2.8.0 torchvision==0.23.0
VIRTUAL_ENV=.venv uv pip install onnx onnxscript onnxruntime hydra-core omegaconf iopath pillow numpy opencv-python-headless tqdm
cp /path/to/teams/scripts/matting/*.py .
# SAMURAI's tracking in place of SAM 2's, for the export and the reference alike
cp /path/to/teams/scripts/matting/samurai/sam2_base.py sam2/modeling/sam2_base.py
cp /path/to/teams/scripts/matting/samurai/kalman_filter.py sam2/utils/kalman_filter.py
VIRTUAL_ENV=.venv uv pip install loguru scipy
# append SAMURAI's tiny-config values to sam2/configs/sam2matting-sam2.1tiny.yaml:
#   samurai_mode: true, stable_frames_threshold: 15, stable_ious_threshold: 0.3, min_obj_score_logits: -1,
#   kf_score_weight: 0.25, memory_bank_iou_threshold: 0.5, memory_bank_obj_score_threshold: 0.0, memory_bank_kf_score_threshold: 0.0
# and make sam2matting_video_predictor's compact output carry best_iou_score and kf_ious (see verify.py)
.venv/bin/python export.py --size 512          # onnx512/{encoder,init,decode,commit}.onnx (fp32)
.venv/bin/python verify.py 40 512              # against the official predictor (SAMURAI mode) on demo/video
.venv/bin/python fp16.py onnx512               # onnx512/*_fp16.onnx for WebGPU
sha256sum onnx512/*.onnx
```

`export.py` keeps the graphs static: the memory bank is seven slots and the
object pointers sixteen, each with a validity mask, so no dynamic axes; the
rotary encoding is real arithmetic (its complex form doesn't export); the
first frame's antialiased mask downsampling is an explicit triangle filter;
the Hiera position embedding is baked for the size. `verify.py` runs the
official `SAM2MattingVideoPredictor` and the graphs side by side over the
demo clip and reports the alpha error per frame (about 1e-8 mean at both
512 and 1024), and dumps a frame sequence the Rust crate's `sequence`
example and `compare_sequence.py` check the tracker against.

The 512 square is the app's: at 1024 the model is 4x the work for an edge
the camera can't resolve anyway; the alpha comes out at 256x256 and is laid
back over the frame.

## Runtimes

- WebGPU (any card): the fp16 graphs, about 18 fps at 512 on an RTX 3070 Ti.
- TensorRT for RTX (NVIDIA, via the `teams-matting-nv` helper): the fp32
  graphs, exact, about 20 ms a frame on the same card. TensorRT's own fp16
  runs the fp16 graphs at 11 ms but with a visibly different edge, and a
  mixed-precision graph it gets wrong, so full precision it is.

## Publishing

Upload the six files to a release of the app's repository as
`sam2matting-tiny-512-{fp16,fp32}-{encoder,init,step}.onnx` and update the
release name, sizes and hashes in `crates/matting/src/pack.rs`.
