#[derive(Default)]
pub struct OcrDelivery {
    pub copy_error: Option<String>,
    pub record_error: Option<String>,
}
impl OcrDelivery {
    pub fn message(&self) -> String {
        match (&self.copy_error, &self.record_error) {
            (Some(e), _) => format!("识别完成，复制失败：{e}（原文已保留，可单独重试复制）"),
            (None, Some(e)) => format!("OCR 已复制，但剪贴板历史保存失败：{e}"),
            _ => "OCR 已复制".into(),
        }
    }
    pub fn complete(&self) -> bool {
        self.copy_error.is_none() && self.record_error.is_none()
    }
}
pub fn deliver(
    copy: impl FnOnce() -> Result<(), String>,
    record: impl FnOnce() -> Result<(), String>,
) -> OcrDelivery {
    match copy() {
        Err(e) => OcrDelivery {
            copy_error: Some(e),
            record_error: None,
        },
        Ok(()) => OcrDelivery {
            copy_error: None,
            record_error: record().err(),
        },
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_failure_does_not_create_a_fake_clipboard_record_and_record_failure_is_partial_success()
    {
        let failed = deliver(
            || Err("locked".into()),
            || panic!("must not record a failed copy"),
        );
        assert!(failed.copy_error.is_some());
        assert!(!failed.complete());
        let partial = deliver(|| Ok(()), || Err("disk full".into()));
        assert!(partial.copy_error.is_none());
        assert!(partial.message().contains("已复制"));
    }
}
