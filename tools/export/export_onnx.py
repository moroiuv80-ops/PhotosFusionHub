"""
Generează modelele ONNX folosite de aplicația Rust, din google/embeddinggemma-2 (+ fețele din OpenCV Zoo).

    python tools/export/export_onnx.py [--model DIR_SAU_ID] [--out models/onnx] [--tokens 140 70] [--skip-faces]

Rezultat în <out>/: lm.onnx(+.data), vision_<T>.onnx(+.data), tokenizer.json, models.local.sha256
și, în <out>/../faces/: yunet.onnx, sface.onnx.
Interfața grafurilor:
  vision_<T>: pixel_values (B, T*9, 768) f32, position_ids (B, T*9, 2) i64 -> soft_tokens (B, T, 512)
  lm: input_ids (B,L) i64, attention_mask (B,L) i64, image_feats (B,L,512) f32, image_mask (B,L) bool
      -> sentence_embedding (B, 768), normalizat L2. Textul folosește lm cu image_mask = false.
Modelul e gated: acceptă termenii Gemma pe pagina Hugging Face și rulează `hf auth login`.
"""
import argparse
import hashlib
import shutil
import sys
from pathlib import Path

import numpy as np
import torch
from torch import nn

REPO_ROOT = Path(__file__).resolve().parents[2]
MIN_COS = 0.999
FACES = {  # nume local -> (repo HF, fișier în repo)
    "yunet.onnx": ("opencv/face_detection_yunet", "face_detection_yunet_2023mar.onnx"),
    "sface.onnx": ("opencv/face_recognition_sface", "face_recognition_sface_2021dec.onnx"),
}


class Vision(nn.Module):
    def __init__(self, m):
        super().__init__()
        self.vt, self.emb = m.vision_tower, m.embed_vision

    def forward(self, pixel_values, position_ids):
        vt = self.vt
        pad = (position_ids == -1).all(dim=-1)
        x = vt.patch_embedder(pixel_values, position_ids, pad)
        out = vt.encoder(inputs_embeds=x, attention_mask=~pad, pixel_position_ids=position_ids)
        h, _ = vt.pooler(hidden_states=out.last_hidden_state, pixel_position_ids=position_ids,
                         padding_positions=pad, output_length=pixel_values.shape[-2] // (vt.config.pooling_kernel_size ** 2))
        if vt.config.standardize:
            h = (h - vt.std_bias.float()) * vt.std_scale.float()
        return self.emb(h.to(x.dtype))


class LM(nn.Module):
    def __init__(self, m, pad_id):
        super().__init__()
        self.lm, self.pad_id = m.language_model, pad_id

    def forward(self, input_ids, attention_mask, image_feats, image_mask):
        ids = torch.where(image_mask, torch.full_like(input_ids, self.pad_id), input_ids)
        emb = self.lm.embed_tokens(ids)
        emb = torch.where(image_mask.unsqueeze(-1), image_feats.to(emb.dtype), emb)
        h = self.lm(inputs_embeds=emb, attention_mask=attention_mask).last_hidden_state
        mask = attention_mask.unsqueeze(-1).to(h.dtype)
        pooled = (h * mask).sum(dim=1) / mask.sum(dim=1).clamp(min=1e-9)
        return pooled / pooled.norm(dim=-1, keepdim=True).clamp(min=1e-12)


def cos(a, b):
    a, b = np.asarray(a, "float64").ravel(), np.asarray(b, "float64").ravel()
    return float(a @ b / (np.linalg.norm(a) * np.linalg.norm(b)))


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(4 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def resolve_model(model):
    if Path(model).is_dir():
        return Path(model)
    from huggingface_hub import snapshot_download
    try:
        return Path(snapshot_download(repo_id=model))
    except Exception as e:  # noqa: BLE001
        sys.exit(f"Nu pot descărca {model}: {e}\nModelul e gated: acceptă termenii pe pagina lui de pe Hugging Face, "
                 "apoi rulează `hf auth login` (sau setează HF_TOKEN).")


def export_graphs(m, pad_id, out, tokens):
    with torch.no_grad():
        for t in tokens:
            n = t * 9
            pv = torch.rand(2, n, 768)
            pos = torch.stack(torch.meshgrid(torch.arange(30), torch.arange(42), indexing="xy"), -1).reshape(-1, 2)[:n]
            if pos.shape[0] < n:
                pos = torch.cat([pos, torch.full((n - pos.shape[0], 2), -1)])
            pos = pos.unsqueeze(0).repeat(2, 1, 1)
            v = Vision(m).eval()
            print(f"vision T={t}: torch out", tuple(v(pv, pos).shape))
            torch.onnx.export(v, (pv, pos), str(out / f"vision_{t}.onnx"), dynamo=True,
                              input_names=["pixel_values", "position_ids"], output_names=["soft_tokens"],
                              dynamic_shapes={"pixel_values": {0: "B"}, "position_ids": {0: "B"}})
        lm = LM(m, pad_id).eval()
        ids = torch.randint(5, 1000, (2, 12))
        am = torch.ones(2, 12, dtype=torch.long)
        am[1, 8:] = 0
        feats, im = torch.zeros(2, 12, 512), torch.zeros(2, 12, dtype=torch.bool)
        B, L = torch.export.Dim("B", min=1, max=64), torch.export.Dim("L", min=2, max=2048)
        torch.onnx.export(lm, (ids, am, feats, im), str(out / "lm.onnx"), dynamo=True,
                          input_names=["input_ids", "attention_mask", "image_feats", "image_mask"],
                          output_names=["sentence_embedding"],
                          dynamic_shapes={k: {0: B, 1: L} for k in ("input_ids", "attention_mask", "image_feats", "image_mask")})


def verify(st, out, tokens):
    """Vectorii ONNX trebuie să egaleze modelul original (cosinus >= MIN_COS); altfel oprește exportul."""
    import onnxruntime as ort
    from PIL import Image
    lm = ort.InferenceSession(str(out / "lm.onnx"), providers=["CPUExecutionProvider"])
    worst = 1.0
    prompt = st.prompts["SearchQuery"]
    for q in ["pisică pe canapea", "a dog running on the beach", "munți cu zăpadă", "birthday cake", "car"]:
        ref = st.encode(q, prompt_name="SearchQuery", normalize_embeddings=True, convert_to_numpy=True)
        enc = st.tokenizer(prompt + q, return_tensors="np")
        ids, am = enc["input_ids"].astype("int64"), enc["attention_mask"].astype("int64")
        got = lm.run(None, {"input_ids": ids, "attention_mask": am, "image_feats": np.zeros((1, ids.shape[1], 512), "float32"),
                            "image_mask": np.zeros(ids.shape, bool)})[0][0]
        c = cos(ref, got)
        worst = min(worst, c)
        print(f"  text {q!r}: cos={c:.6f}")
    rng = np.random.default_rng(0)
    for t in tokens:
        vis = ort.InferenceSession(str(out / f"vision_{t}.onnx"), providers=["CPUExecutionProvider"])
        for k in range(2):
            im = Image.fromarray(rng.integers(0, 255, (480 + 64 * k, 640, 3), dtype=np.uint8))  # zgomot: acoperă toate canalele
            kw = {"image": {"max_soft_tokens": t}}
            ref = st.encode({"image": im}, normalize_embeddings=True, convert_to_numpy=True, processing_kwargs=kw)
            f = st[0].preprocess([{"image": im}], processing_kwargs=kw)
            ids, am = f["input_ids"].numpy().astype("int64"), f["attention_mask"].numpy().astype("int64")
            soft = vis.run(None, {"pixel_values": f["pixel_values"].numpy().astype("float32"),
                                  "position_ids": f["image_position_ids"].numpy().astype("int64")})[0]
            im_mask = ids == 258880
            full = np.zeros((1, ids.shape[1], 512), "float32")
            full[0, im_mask[0]] = soft[0, :int(im_mask.sum())]
            got = lm.run(None, {"input_ids": ids, "attention_mask": am, "image_feats": full, "image_mask": im_mask})[0][0]
            c = cos(ref, got)
            worst = min(worst, c)
            print(f"  imagine T={t} #{k}: cos={c:.6f}")
    if worst < MIN_COS:
        sys.exit(f"EȘUAT: cosinus minim {worst:.6f} < {MIN_COS}. Versiunile din requirements.txt nu se potrivesc modelului?")
    print(f"verificare OK (cosinus minim {worst:.6f})")


def get_faces(out):
    from huggingface_hub import hf_hub_download
    want = {}
    for line in (REPO_ROOT / "models.sha256").read_text().splitlines():
        h, _, name = line.strip().partition(" *")
        want[name] = h
    faces = out.parent / "faces"
    faces.mkdir(parents=True, exist_ok=True)
    for name, (repo, fname) in FACES.items():
        dest = faces / name
        shutil.copyfile(hf_hub_download(repo, fname), dest)
        if sha256(dest) != want[f"../faces/{name}"]:
            dest.unlink()
            sys.exit(f"SHA-256 greșit pentru {name} (alt fișier decât cel așteptat în models.sha256)")
        print("fețe:", dest)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", default="google/embeddinggemma-2", help="folder local sau id Hugging Face")
    ap.add_argument("--out", default="models/onnx")
    ap.add_argument("--tokens", type=int, nargs="+", default=[140, 70], help="bugete de soft tokens pentru vision")
    ap.add_argument("--skip-faces", action="store_true")
    a = ap.parse_args()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)

    src = resolve_model(a.model)
    shutil.copyfile(src / "tokenizer.json", out / "tokenizer.json")
    from sentence_transformers import SentenceTransformer
    st = SentenceTransformer(str(src), device="cpu", model_kwargs={"torch_dtype": torch.float32}, config_kwargs={"audio_config": None})
    m = st[0].model.eval().float()
    export_graphs(m, m.config.text_config.pad_token_id, out, a.tokens)
    verify(st, out, a.tokens)

    names = ["lm.onnx", "lm.onnx.data", "tokenizer.json"] + [f"vision_{t}{s}" for t in a.tokens for s in (".onnx", ".onnx.data")]
    (out / "models.local.sha256").write_text("".join(f"{sha256(out / n)} *{n}\n" for n in names if (out / n).is_file()), encoding="utf-8")
    print("scris", out / "models.local.sha256")
    if not a.skip_faces:
        get_faces(out)


if __name__ == "__main__":
    main()
