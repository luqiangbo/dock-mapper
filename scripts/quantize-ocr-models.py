#!/usr/bin/env python3
"""
将 DockMapper 内置的 PaddleOCR ONNX 模型（FP32）量化为动态 INT8（QUInt8）模型。

推荐通过 uv 在隔离环境中运行（无需全局安装 Python 依赖）：
  uv run --with onnx --with onnxruntime python scripts/quantize-ocr-models.py

常用参数：
  --input-dir  <目录>   原始 FP32 ONNX 模型目录（默认 resources/ocr）
  --output-dir <目录>   输出目录（默认就地覆盖 input-dir，写入前先校验推理与相似度）
  --backup-dir <目录>   可选，量化前将原始模型备份到该目录
  --models <文件名...>  指定要量化的模型（默认 PP-OCRv6_small_det.onnx PP-OCRv6_small_rec.onnx）
  --dry-run             仅生成到临时目录并输出体积与相似度校验，不覆盖目标文件
"""

from __future__ import annotations

import argparse
import os
import shutil
import sys
import tempfile
from pathlib import Path

import numpy as np
import onnx
import onnxruntime as ort
from onnxruntime.quantization import QuantType, quantize_dynamic
from onnxruntime.quantization.shape_inference import quant_pre_process

DEFAULT_MODELS = (
    "PP-OCRv6_small_det.onnx",
    "PP-OCRv6_small_rec.onnx",
)


def _dummy_input_for(session: ort.InferenceSession) -> dict[str, np.ndarray]:
    feeds: dict[str, np.ndarray] = {}
    for inp in session.get_inputs():
        shape: list[int] = []
        for idx, dim in enumerate(inp.shape):
            if isinstance(dim, int) and dim > 0:
                shape.append(dim)
            elif idx == 0:
                shape.append(1)
            elif idx == 1:
                shape.append(3)
            elif idx == 2:
                # det 通常 32 的倍数，rec 通常高度 48
                shape.append(48 if "rec" in inp.name.lower() else 128)
            else:
                shape.append(256)
        # 构造高对比度模拟白底黑字条纹（避免纯随机噪声在稀疏概率图上放大余弦误差）
        arr = np.full(shape, 0.9, dtype=np.float32)
        if len(shape) == 4:
            h, w = shape[2], shape[3]
            for y in range(h // 4, (3 * h) // 4, 8):
                arr[:, :, y : y + 3, w // 8 : (7 * w) // 8 : 6] = -0.9
        feeds[inp.name] = arr
    return feeds


def _verify_quantized(fp32_path: Path, int8_path: Path) -> tuple[float, float, tuple[int, ...]]:
    opts = ort.SessionOptions()
    opts.log_severity_level = 3
    fp32_sess = ort.InferenceSession(str(fp32_path), opts, providers=["CPUExecutionProvider"])
    int8_sess = ort.InferenceSession(str(int8_path), opts, providers=["CPUExecutionProvider"])

    feeds = _dummy_input_for(fp32_sess)
    fp32_out = fp32_sess.run(None, feeds)[0]
    int8_out = int8_sess.run(None, feeds)[0]

    if fp32_out.shape != int8_out.shape:
        raise RuntimeError(f"输出形状不一致: FP32={fp32_out.shape} vs INT8={int8_out.shape}")
    if not np.isfinite(int8_out).all():
        raise RuntimeError("INT8 模型输出包含 NaN/Inf")

    a = fp32_out.astype(np.float64).ravel()
    b = int8_out.astype(np.float64).ravel()
    denom = float(np.linalg.norm(a) * np.linalg.norm(b))
    cosine = float(np.dot(a, b) / denom) if denom > 0 else 1.0
    mean_abs = float(np.mean(np.abs(a - b)))
    return cosine, mean_abs, tuple(int8_out.shape)


def quantize_one(src: Path, dst: Path, *, dry_run: bool, backup_dir: Path | None) -> None:
    if not src.is_file():
        raise FileNotFoundError(f"未找到模型文件: {src}")

    src_mb = src.stat().st_size / (1024 * 1024)
    with tempfile.TemporaryDirectory(prefix="dockmapper_ocr_quant_") as tmp:
        tmp_dir = Path(tmp)
        pre_path = tmp_dir / f"{src.stem}.prep.onnx"
        out_path = tmp_dir / f"{src.stem}.int8.onnx"

        # 1. 预处理（形状推导 + 图优化，提升量化精度与兼容性）
        try:
            quant_pre_process(
                input_model_path=str(src),
                output_model_path=str(pre_path),
                skip_symbolic_shape=True,
                auto_merge=True,
            )
            model_to_quant = pre_path
        except Exception as exc:  # pragma: no cover - 部分动态轴模型跳过预处理仍可量化
            print(f"[warn] {src.name} 预处理跳过（{exc}），直接从原模型量化")
            model_to_quant = src

        # 2. 动态 INT8（QUInt8 + per-channel）量化，兼容 x86_64 CPU ConvInteger / MatMulInteger
        quantize_dynamic(
            model_input=str(model_to_quant),
            model_output=str(out_path),
            weight_type=QuantType.QUInt8,
            per_channel=True,
            reduce_range=False,
            extra_options={"DefaultTensorType": onnx.TensorProto.FLOAT},
        )

        # 3. 校验模型合法性与推理相似度
        onnx.checker.check_model(str(out_path))
        cosine, mean_abs, out_shape = _verify_quantized(src, out_path)
        dst_mb = out_path.stat().st_size / (1024 * 1024)
        ratio = (1.0 - dst_mb / src_mb) * 100.0 if src_mb > 0 else 0.0

        print(
            f"[ok] {src.name}: {src_mb:.2f} MB -> {dst_mb:.2f} MB "
            f"(-{ratio:.1f}%), output={out_shape}, cosine={cosine:.4f}, mean_abs={mean_abs:.5f}"
        )

        if cosine < 0.85 and mean_abs > 0.05:
            raise RuntimeError(
                f"{src.name} 量化后误差过大 (cosine={cosine:.4f}, mean_abs={mean_abs:.5f})，已中止覆盖"
            )

        if dry_run:
            return

        if backup_dir is not None:
            backup_dir.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, backup_dir / src.name)

        dst.parent.mkdir(parents=True, exist_ok=True)
        # 原子替换，避免中断留下半成品
        staged = dst.with_suffix(dst.suffix + ".tmp")
        shutil.copy2(out_path, staged)
        os.replace(staged, dst)


def main() -> int:
    parser = argparse.ArgumentParser(description="量化 DockMapper 内置 PaddleOCR ONNX 模型为 INT8")
    parser.add_argument(
        "--input-dir",
        type=Path,
        default=Path("resources/ocr"),
        help="原始 FP32 模型目录",
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        default=None,
        help="输出目录（默认覆盖 input-dir）",
    )
    parser.add_argument(
        "--backup-dir",
        type=Path,
        default=None,
        help="可选：覆盖前将原 FP32 模型备份到此目录",
    )
    parser.add_argument(
        "--models",
        nargs="+",
        default=list(DEFAULT_MODELS),
        help="要量化的 ONNX 文件名列表",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="仅验证量化效果与体积，不写入目标目录",
    )
    args = parser.parse_args()

    out_dir = args.output_dir or args.input_dir
    for name in args.models:
        quantize_one(
            args.input_dir / name,
            out_dir / name,
            dry_run=args.dry_run,
            backup_dir=args.backup_dir,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
