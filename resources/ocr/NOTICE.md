# OCR model attribution

This directory bundles PP-OCRv6 small ONNX detection/recognition models and
their character dictionary for the embedded local ONNX engine.

Distribution: RapidAI/RapidOCR model release `v3.9.2`.
[Official model manifest](https://github.com/RapidAI/RapidOCR/blob/main/python/rapidocr/default_models.yaml).

| Bundled file | Upstream name | Quantization | Bundled SHA-256 |
| --- | --- | --- | --- |
| `PP-OCRv6_small_det.onnx` | `PP-OCRv6_det_small.onnx` (FP32 `090f04ab...4e1ff94f`) | Dynamic INT8 (`QUInt8`, per-channel) via `scripts/quantize-ocr-models.py` | `b5e749bfa20fcf389d00a3498709b34ad6089907adfd8ff81c04f0ae1ebf877f` |
| `PP-OCRv6_small_rec.onnx` | `PP-OCRv6_rec_small.onnx` (FP32 `6f327246...b3c14884`) | Dynamic INT8 (`QUInt8`, per-channel) via `scripts/quantize-ocr-models.py` | `bd106d9b89df56119a889ddb1881d128a88ce057329af1761de42eb82ee351b4` |
| `ppocr_keys_v6_small.txt` | `ppocrv6_dict.txt` | Unmodified | `b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d` |

Verified on 2026-09-05 (FP32 upstream checksums) and quantized to INT8 on 2026-12-05
(det: 9.47 MB -> 2.55 MB, rec: 20.25 MB -> 5.43 MB, total: 29.72 MB -> 7.98 MB).
The dictionary is byte-identical to the [upstream small-model dictionary](https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.9.2/paddle/PP-OCRv6/rec/PP-OCRv6_rec_small/ppocrv6_dict.txt).
This verifies resource identity, not inference accuracy or runtime initialization.

The files are bundled solely for offline OCR. No model is downloaded at runtime
and no screenshot is sent to a remote OCR service. No MNN model is bundled.
