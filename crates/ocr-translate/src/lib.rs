//! ocr-translate 的 M0 crate 骨架；业务实现在后续里程碑接入。

use image as _;
use paddleocr_rs_onnx as _;
use reqwest as _;
use rustls as _;
use storage as _;
use thiserror as _;
use tracing as _;
