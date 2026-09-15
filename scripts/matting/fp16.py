"""Halve an export's weights for the WebGPU runtime (inputs and outputs stay
float32): onnxruntime's converter, with the converter's duplicate node
names made unique so the graphs load."""
import os, sys
import onnx, onnxruntime as ort
from onnxruntime.transformers import float16

src = sys.argv[1] if len(sys.argv) > 1 else "onnx512"
for name in ["encoder", "init", "decode", "commit"]:
    m = onnx.load(f"{src}/{name}.onnx")
    h = float16.convert_float_to_float16(m, keep_io_types=True)
    seen = {}
    for n in h.graph.node:
        if n.name in seen:
            seen[n.name] += 1
            n.name = f"{n.name}_dup{seen[n.name]}"
        else:
            seen[n.name] = 0
    onnx.save(h, f"{src}/{name}_fp16.onnx")
    ort.InferenceSession(f"{src}/{name}_fp16.onnx", providers=["CPUExecutionProvider"])
    print(name, "fp16", os.path.getsize(f"{src}/{name}_fp16.onnx") // 1024, "KB")
