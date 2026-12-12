//! storage 的 M0 crate 骨架；业务实现在后续里程碑接入。

use image as _;
use rusqlite as _;
use serde as _;
use serde_json as _;
use thiserror as _;
use tracing as _;
