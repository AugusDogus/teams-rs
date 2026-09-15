"""Export SAM2Matting (SAM2.1 Tiny variant) as three static-shape ONNX graphs
for a single tracked person on a live camera:

  encoder.onnx  image[1,3,1024,1024] -> feat0[1,32,256,256], feat1[1,64,128,128], feat2[1,256,64,64]
  init.onnx     feats + image + points[1,6,2] labels[1,6]       -> maskmem[1,64,64,64], obj_ptr[1,256], object_score[1,1], alpha[1,1,512,512]
                (SAM 2's own decoder on point prompts: label 1 person, 0 not, -1 padding; the mask's
                extent is SAM's idea of the object the points are on)
  decode.onnx   feats + image + memory bank (7 frames, masked) + object pointers (16, masked)
                -> masks[1,3,LOW,LOW] (the three candidates), ious[1,3], tokens[1,3,256], object_score[1,1],
                   boxes[1,3,4] (each candidate's box at the square, zeros when empty)
  commit.onnx   feats + image + the chosen mask[1,1,LOW,LOW] + token[1,256] + object_score
                -> maskmem, obj_ptr, alpha
                (the choice between the candidates is SAMURAI's, made outside: a Kalman filter on the
                 person's box scores each candidate's motion consistency against SAM's predicted IoU)

The memory bank and pointer list are fixed-size and padded; a 0/1 validity
vector per slot masks padded entries out of the cross-attention, so the graphs
have no dynamic axes. Rotary encoding is rewritten with real arithmetic
(view_as_complex does not export). Antialiased mask downsampling is written as
an explicit 8-tap triangle filter.
"""
import argparse
import math
import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

from sam2.build_sam import build_sam2matting_video_predictor

NUM_MEM = 7      # num_maskmem: 1 conditioning frame + 6 previous frames
MAX_PTR = 16     # max_obj_ptrs_in_encoder
IMG = 1024
FEAT = 64        # IMG / 16
TOKENS = FEAT * FEAT
LOW = 256        # IMG / 4: low-res mask size
MEM_DIM = 64
HID = 256
NEG = -10000.0
MAX_POINTS = 6
NO_OBJ_SCORE = -1024.0
# SAMURAI's object-presence threshold on the score logit (SAM 2's is 0).
MIN_OBJ_SCORE = -1.0


def configure(size: int):
    """Set the module's geometry for a square input of `size` pixels."""
    global IMG, FEAT, TOKENS, LOW
    IMG, FEAT, TOKENS, LOW = size, size // 16, (size // 16) ** 2, size // 4


def build(config, checkpoint, size):
    m = build_sam2matting_video_predictor(config, checkpoint, device="cpu", hydra_overrides_extra=[f"++model.image_size={size}"])
    m.eval()
    configure(size)
    return m


def antialias_down4(x: torch.Tensor) -> torch.Tensor:
    """F.interpolate(x, scale 1/4, bilinear, antialias=True, align_corners=False)
    as a separable 8-tap triangle filter; border taps are dropped and the
    remaining weights renormalised, as torch does."""
    w = torch.tensor([0.125, 0.375, 0.625, 0.875, 0.875, 0.625, 0.375, 0.125], dtype=x.dtype)
    c = x.shape[1]
    kx = w.view(1, 1, 1, 8).repeat(c, 1, 1, 1)
    ky = w.view(1, 1, 8, 1).repeat(c, 1, 1, 1)
    n = x.shape[-1]
    ones = torch.ones(1, 1, 1, n, dtype=x.dtype)
    norm_x = F.conv2d(ones, w.view(1, 1, 1, 8), stride=(1, 4), padding=(0, 2))
    norm_y = norm_x.transpose(-1, -2)
    x = F.conv2d(x, kx, stride=(1, 4), padding=(0, 2), groups=c) / norm_x
    x = F.conv2d(x, ky, stride=(4, 1), padding=(2, 0), groups=c) / norm_y
    return x


class Rope(nn.Module):
    """Real-valued rotary encoding matching sam2's apply_rotary_enc."""

    def __init__(self, freqs_cis: torch.Tensor):
        super().__init__()
        # freqs_cis: [TOKENS, head_dim/2] complex
        self.register_buffer("cos", freqs_cis.real.contiguous().float())
        self.register_buffer("sin", freqs_cis.imag.contiguous().float())

    def forward(self, x: torch.Tensor, repeat: int = 1) -> torch.Tensor:
        # x: [B, H, N, D]; pairs are adjacent (even, odd)
        cos, sin = self.cos, self.sin
        if repeat > 1:
            cos = cos.repeat(repeat, 1)
            sin = sin.repeat(repeat, 1)
        xe = x[..., 0::2]
        xo = x[..., 1::2]
        oe = xe * cos - xo * sin
        oo = xe * sin + xo * cos
        return torch.stack([oe, oo], dim=-1).flatten(-2)


def rope_attention(attn, rope: Rope, q, k, v, num_k_exclude_rope=0, bias=None):
    q = attn.q_proj(q)
    k = attn.k_proj(k)
    v = attn.v_proj(v)
    q = attn._separate_heads(q, attn.num_heads)
    k = attn._separate_heads(k, attn.num_heads)
    v = attn._separate_heads(v, attn.num_heads)
    num_k_rope = k.size(-2) - num_k_exclude_rope
    q = rope(q)
    if num_k_exclude_rope > 0:
        k_rope = rope(k[:, :, :num_k_rope], repeat=num_k_rope // q.size(-2))
        k = torch.cat([k_rope, k[:, :, num_k_rope:]], dim=2)
    else:
        k = rope(k, repeat=num_k_rope // q.size(-2))
    out = F.scaled_dot_product_attention(q, k, v, attn_mask=bias)
    out = attn._recombine_heads(out)
    return attn.out_proj(out)


class MemoryAttention(nn.Module):
    """sam2 MemoryAttention.forward with a key-padding bias on the memory."""

    def __init__(self, ma):
        super().__init__()
        self.ma = ma
        self.self_rope = nn.ModuleList([Rope(l.self_attn.compute_cis(end_x=FEAT, end_y=FEAT)) for l in ma.layers])
        self.cross_rope = nn.ModuleList([Rope(l.cross_attn_image.compute_cis(end_x=FEAT, end_y=FEAT)) for l in ma.layers])

    def forward(self, curr, curr_pos, memory, memory_pos, num_obj_ptr_tokens, bias):
        # curr/curr_pos: [N,1,C]; memory/memory_pos: [L,1,64]; bias: [1,1,1,L]
        output = curr + 0.1 * curr_pos
        output = output.transpose(0, 1)
        curr_pos = curr_pos.transpose(0, 1)
        memory = memory.transpose(0, 1)
        memory_pos = memory_pos.transpose(0, 1)
        for i, layer in enumerate(self.ma.layers):
            # self attention
            tgt2 = layer.norm1(output)
            q = k = tgt2 + curr_pos if layer.pos_enc_at_attn else tgt2
            tgt2 = rope_attention(layer.self_attn, self.self_rope[i], q, k, tgt2)
            output = output + tgt2
            # cross attention
            tgt2 = layer.norm2(output)
            q = tgt2 + curr_pos if layer.pos_enc_at_cross_attn_queries else tgt2
            k = memory + memory_pos if layer.pos_enc_at_cross_attn_keys else memory
            tgt2 = rope_attention(layer.cross_attn_image, self.cross_rope[i], q, k, memory, num_obj_ptr_tokens, bias)
            output = output + tgt2
            # feed forward
            tgt2 = layer.norm3(output)
            tgt2 = layer.linear2(layer.activation(layer.linear1(tgt2)))
            output = output + tgt2
        return self.ma.norm(output).transpose(0, 1)


class Encoder(nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m
        # The Hiera position embedding is a bicubic resize of a parameter to the
        # fixed token grid: bake it so the graph carries no Resize/Tile.
        trunk = m.image_encoder.trunk
        with torch.no_grad():
            pe = trunk._get_pos_embed((IMG // 4, IMG // 4)).clone()
        self.register_buffer("pos_embed", pe)
        trunk._get_pos_embed = lambda hw: self.pos_embed

    def forward(self, image):
        out = self.m.image_encoder(image)
        f0 = self.m.sam_mask_decoder.conv_s0(out["backbone_fpn"][0])
        f1 = self.m.sam_mask_decoder.conv_s1(out["backbone_fpn"][1])
        f2 = out["backbone_fpn"][2]
        return f0, f1, f2


class Common(nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def sam_heads(self, pix_feat, f0, f1, mask_inputs=None, multimask=False):
        return self.m._forward_sam_heads(
            backbone_features=pix_feat,
            point_inputs=None,
            mask_inputs=mask_inputs,
            high_res_features=[f0, f1],
            multimask_output=multimask,
        )

    def alpha(self, f0, f1, f2, low_res_masks, image):
        mask_inputs = (low_res_masks > 0).float()
        a, _, _ = self.m._forward_alpha_heads(mask_inputs=mask_inputs, high_res_features=[f0, f1, f2], image=image)
        return a

    def encode_memory(self, f2, high_res_masks, object_score_logits, binarize=False):
        # binarize_mask_from_pts_for_mem_enc: prompted (first) frames store a hard mask
        prob = (high_res_masks > 0).float() if binarize else torch.sigmoid(high_res_masks)
        mask_for_mem = prob * 20.0 - 10.0
        out = self.m.memory_encoder(f2, mask_for_mem, skip_mask_sigmoid=True)
        feats = out["vision_features"]
        is_obj = (object_score_logits > 0).float()
        feats = feats + (1 - is_obj[..., None, None]) * self.m.no_obj_embed_spatial[..., None, None].expand(*feats.shape)
        return feats


class Init(Common):
    """First frame, prompted with points through SAM 2's prompt encoder and
    mask decoder (add_new_points_or_box + preflight): the object the points
    are on, at its own extent."""

    def forward(self, f0, f1, f2, image, point_coords, point_labels):
        m = self.m
        # An init frame has no memory: the no-memory embedding is added instead.
        pix = f2 + m.no_mem_embed.reshape(1, HID, 1, 1)
        point_inputs = {"point_coords": point_coords, "point_labels": point_labels}
        outs = m._forward_sam_heads(
            backbone_features=pix, point_inputs=point_inputs, mask_inputs=None, high_res_features=[f0, f1], multimask_output=False
        )
        low_res_masks, high_res_masks, obj_ptr, object_score_logits = outs[3], outs[4], outs[5], outs[6]
        mem_masks = F.interpolate(low_res_masks, size=(IMG, IMG), mode="bilinear", align_corners=False)
        maskmem = self.encode_memory(f2, mem_masks, object_score_logits, binarize=True)
        alpha = self.alpha(f0, f1, f2, low_res_masks, image)
        return maskmem, obj_ptr, object_score_logits, alpha


def candidate_boxes(high: torch.Tensor) -> torch.Tensor:
    """Each mask's box [x1, y1, x2, y2] (inclusive pixel indices of where it is
    above zero; zeros for an empty mask), as SAMURAI takes them from the
    high-resolution masks. `high`: [1, K, H, W] logits -> [1, K, 4]."""
    present = high > 0.0
    cols = present.any(dim=2)  # [1,K,W]
    rows = present.any(dim=3)  # [1,K,H]
    w = high.shape[-1]
    h = high.shape[-2]
    ix = torch.arange(w, dtype=torch.float32)
    iy = torch.arange(h, dtype=torch.float32)
    x1 = torch.where(cols, ix, torch.full_like(ix, float(w))).amin(dim=-1)
    x2 = torch.where(cols, ix, torch.full_like(ix, -1.0)).amax(dim=-1)
    y1 = torch.where(rows, iy, torch.full_like(iy, float(h))).amin(dim=-1)
    y2 = torch.where(rows, iy, torch.full_like(iy, -1.0)).amax(dim=-1)
    empty = ~cols.any(dim=-1)
    boxes = torch.stack([x1, y1, x2, y2], dim=-1)
    return torch.where(empty[..., None], torch.zeros_like(boxes), boxes)


class Decode(Common):
    """Every later frame up to the candidate choice: memory attention, SAM's
    decoder with its three candidate masks, their predicted IoUs, output
    tokens, the object score, and each candidate's box."""

    def __init__(self, m, pos2, maskmem_pos):
        super().__init__(m)
        self.attn = MemoryAttention(m.memory_attention)
        self.register_buffer("pos2", pos2.flatten(2).permute(2, 0, 1).contiguous())            # [4096,1,256]
        self.register_buffer("maskmem_pos", maskmem_pos.flatten(2).permute(2, 0, 1).contiguous())  # [4096,1,64]

    def forward(self, f0, f1, f2, image, mem_feats, mem_tpos_idx, mem_valid, obj_ptrs, obj_pos_pe, ptr_valid):
        m = self.m
        # spatial memory tokens, frame-major
        spatial = mem_feats.permute(0, 2, 3, 1).reshape(NUM_MEM * TOKENS, 1, MEM_DIM)
        tpos = m.maskmem_tpos_enc[mem_tpos_idx]                        # [7,1,1,64]
        spatial_pos = (self.maskmem_pos[None] + tpos).reshape(NUM_MEM * TOKENS, 1, MEM_DIM)
        # object pointer tokens, 4 per pointer
        obj_pos = m.obj_ptr_tpos_proj(obj_pos_pe)[:, None, :]          # [16,1,64]
        ptrs = obj_ptrs.reshape(MAX_PTR, 1, HID // MEM_DIM, MEM_DIM).permute(0, 2, 1, 3).reshape(MAX_PTR * 4, 1, MEM_DIM)
        obj_pos = obj_pos.repeat_interleave(HID // MEM_DIM, dim=0)
        memory = torch.cat([spatial, ptrs], dim=0)
        memory_pos = torch.cat([spatial_pos, obj_pos], dim=0)
        valid = torch.cat([mem_valid.repeat_interleave(TOKENS), ptr_valid.repeat_interleave(4)])
        bias = ((1.0 - valid) * NEG).view(1, 1, 1, -1)

        curr = f2.flatten(2).permute(2, 0, 1)
        pix = self.attn(curr, self.pos2, memory, memory_pos, MAX_PTR * 4, bias)
        pix = pix.permute(1, 2, 0).view(1, HID, FEAT, FEAT)
        # SAM's decoder without a prompt (the memory is the prompt), all three masks.
        coords = torch.zeros(1, 1, 2)
        labels = -torch.ones(1, 1, dtype=torch.int32)
        sparse, dense = m.sam_prompt_encoder(points=(coords, labels), boxes=None, masks=None)
        low_res_multimasks, ious, tokens, object_score_logits = m.sam_mask_decoder(
            image_embeddings=pix,
            image_pe=m.sam_prompt_encoder.get_dense_pe(),
            sparse_prompt_embeddings=sparse,
            dense_prompt_embeddings=dense,
            multimask_output=True,
            repeat_image=False,
            high_res_features=[f0, f1],
        )
        is_obj = object_score_logits > MIN_OBJ_SCORE
        masks = torch.where(is_obj[:, None, None], low_res_multimasks, NO_OBJ_SCORE).float()
        high = F.interpolate(masks, size=(IMG, IMG), mode="bilinear", align_corners=False)
        boxes = candidate_boxes(high)
        return masks, ious, tokens, object_score_logits, boxes


class Commit(Common):
    """The chosen candidate carried forward: its object pointer, its memory
    and the frame's alpha."""

    def forward(self, f0, f1, f2, image, mask, token, object_score_logits):
        m = self.m
        obj_ptr = m.obj_ptr_proj(token)
        is_obj = (object_score_logits > MIN_OBJ_SCORE).float()
        obj_ptr = is_obj * obj_ptr + (1 - is_obj) * m.no_obj_ptr
        high_res_masks = F.interpolate(mask, size=(IMG, IMG), mode="bilinear", align_corners=False)
        maskmem = self.encode_memory(f2, high_res_masks, object_score_logits)
        alpha = self.alpha(f0, f1, f2, mask, image)
        return maskmem, obj_ptr, alpha


def sine_pe(pos: np.ndarray, dim: int = HID, temperature: float = 10000.0) -> np.ndarray:
    """get_1d_sine_pe in numpy: pos [M] -> [M, dim]."""
    pe_dim = dim // 2
    dim_t = np.arange(pe_dim, dtype=np.float32)
    dim_t = temperature ** (2 * (dim_t // 2) / pe_dim)
    e = pos[:, None] / dim_t
    return np.concatenate([np.sin(e), np.cos(e)], axis=-1).astype(np.float32)


def export(module, args, path, input_names, output_names):
    torch.onnx.export(
        module, args, path, export_params=True, opset_version=17, do_constant_folding=True,
        input_names=input_names, output_names=output_names, dynamo=False,
    )
    import onnx
    onnx.checker.check_model(onnx.load(path))
    print("wrote", path)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--checkpoint", default="checkpoints/SAM2Matting-SAM2.1Tiny.pt")
    ap.add_argument("--config", default="configs/sam2matting-sam2.1tiny.yaml")
    ap.add_argument("--out", default=None)
    ap.add_argument("--size", type=int, default=1024)
    a = ap.parse_args()
    import os
    a.out = a.out or f"onnx{a.size}"
    os.makedirs(a.out, exist_ok=True)

    m = build(a.config, a.checkpoint, a.size)

    with torch.no_grad():
        image = torch.randn(1, 3, IMG, IMG)
        enc = Encoder(m)
        f0, f1, f2 = enc(image)
        pos2 = m.image_encoder(image)["vision_pos_enc"][-1]
        maskmem_pos = m.memory_encoder(f2, torch.zeros(1, 1, IMG, IMG), skip_mask_sigmoid=True)["vision_pos_enc"][-1]
        print("feats", f0.shape, f1.shape, f2.shape, "pos2", pos2.shape, "maskmem_pos", maskmem_pos.shape)

        # sanity: antialias filter vs torch
        x = torch.rand(1, 1, IMG, IMG) * 20 - 10
        ref = F.interpolate(x, size=(LOW, LOW), mode="bilinear", align_corners=False, antialias=True)
        got = antialias_down4(x)
        inner = (ref - got)[..., 4:-4, 4:-4].abs().max().item()
        print("antialias max err inner %.2e edge %.2e" % (inner, (ref - got).abs().max().item()))

        # sanity: real rope vs complex rope
        from sam2.modeling.position_encoding import apply_rotary_enc
        layer = m.memory_attention.layers[0]
        cis = layer.cross_attn_image.compute_cis(end_x=FEAT, end_y=FEAT)
        rope = Rope(cis)
        q = torch.randn(1, 1, TOKENS, HID)
        k = torch.randn(1, 1, 3 * TOKENS, HID)
        rq, rk = apply_rotary_enc(q, k, freqs_cis=cis, repeat_freqs_k=True)
        print("rope max err q %.2e k %.2e" % ((rq - rope(q)).abs().max().item(), (rk - rope(k, 3)).abs().max().item()))

        export(enc, (image,), f"{a.out}/encoder.onnx", ["image"], ["feat0", "feat1", "feat2"])

        init = Init(m)
        point_coords = torch.tensor([[[IMG * 0.5, IMG * 0.3], [IMG * 0.5, IMG * 0.5], [IMG * 0.5, IMG * 0.7], [0., 0.], [0., 0.], [0., 0.]]])
        point_labels = torch.tensor([[1, 1, 1, -1, -1, -1]], dtype=torch.int32)
        export(init, (f0, f1, f2, image, point_coords, point_labels), f"{a.out}/init.onnx",
               ["feat0", "feat1", "feat2", "image", "point_coords", "point_labels"], ["maskmem", "obj_ptr", "object_score", "alpha"])

        decode = Decode(m, pos2, maskmem_pos)
        mem_feats = torch.randn(NUM_MEM, MEM_DIM, FEAT, FEAT)
        mem_tpos_idx = torch.tensor([6, 0, 1, 2, 3, 4, 5], dtype=torch.int64)
        mem_valid = torch.ones(NUM_MEM)
        obj_ptrs = torch.randn(MAX_PTR, HID)
        obj_pos_pe = torch.from_numpy(sine_pe(np.arange(MAX_PTR, dtype=np.float32) / (MAX_PTR - 1)))
        ptr_valid = torch.ones(MAX_PTR)
        export(decode, (f0, f1, f2, image, mem_feats, mem_tpos_idx, mem_valid, obj_ptrs, obj_pos_pe, ptr_valid),
               f"{a.out}/decode.onnx",
               ["feat0", "feat1", "feat2", "image", "mem_feats", "mem_tpos_idx", "mem_valid", "obj_ptrs", "obj_pos_pe", "ptr_valid"],
               ["masks", "ious", "tokens", "object_score", "boxes"])
        commit = Commit(m)
        mask = torch.randn(1, 1, LOW, LOW)
        token = torch.randn(1, HID)
        score = torch.tensor([[5.0]])
        export(commit, (f0, f1, f2, image, mask, token, score), f"{a.out}/commit.onnx",
               ["feat0", "feat1", "feat2", "image", "mask", "token", "object_score"], ["maskmem", "obj_ptr", "alpha"])


if __name__ == "__main__":
    main()
