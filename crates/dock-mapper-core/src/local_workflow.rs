//! One finite local flow. No graph, persistence, plugin execution or network steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Input,
    Ocr,
    Review,
    Copied,
    CopyFailed,
    Failed,
    Cancelled,
}
pub struct LocalWorkflow {
    pub step: Step,
    pub raw: Option<String>,
    pub confirmed: Option<String>,
    version: u64,
}
impl Default for LocalWorkflow {
    fn default() -> Self {
        Self {
            step: Step::Input,
            raw: None,
            confirmed: None,
            version: 0,
        }
    }
}
impl LocalWorkflow {
    pub fn begin_ocr(&mut self, version: u64) {
        self.version = version;
        self.step = Step::Ocr;
    }
    pub fn accept_ocr(&mut self, version: u64, text: String) -> bool {
        if self.version != version || self.step != Step::Ocr {
            return false;
        }
        if text.trim().is_empty() {
            self.step = Step::Failed;
            return false;
        }
        self.raw = Some(text);
        self.step = Step::Review;
        true
    }
    pub fn fail_ocr(&mut self, version: u64) {
        if self.version == version && self.step == Step::Ocr {
            self.step = Step::Failed;
        }
    }
    pub fn cancel(&mut self) {
        self.step = Step::Cancelled;
    }
    pub fn copy(
        &mut self,
        version: u64,
        text: String,
        operation: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.version != version || !matches!(self.step, Step::Review | Step::CopyFailed) {
            return Err("流程已取消、过期或尚未完成识别".into());
        }
        if text.trim().is_empty() || text.chars().count() > 50000 {
            return Err("核对文字须为1～50000字符".into());
        }
        self.confirmed = Some(text.clone());
        match operation(&text) {
            Ok(()) => {
                self.step = Step::Copied;
                Ok(())
            }
            Err(e) => {
                self.step = Step::CopyFailed;
                Err(e)
            }
        }
    }
    pub fn message(&self) -> &'static str {
        match self.step {
            Step::Input => "输入已选择 → 等待识别",
            Step::Ocr => "输入已冻结 → 离线OCR中 → 等待核对 → 未复制",
            Step::Review => "离线OCR完成 → 请核对/编辑 → 确认后复制",
            Step::Copied => "输入 → OCR → 用户核对 → 复制成功",
            Step::CopyFailed => "核对文字已保留 → 复制失败，可单独重试",
            Step::Failed => "OCR未完成，输入保留；可重试本地流程",
            Step::Cancelled => "流程已取消，原文保留；已发生的复制不会撤回",
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn recognition_requires_review_and_copy_failure_retries_only_explicitly() {
        let mut flow = LocalWorkflow::default();
        flow.begin_ocr(7);
        assert!(flow.accept_ocr(7, "raw".into()));
        let calls = Cell::new(0);
        assert_eq!(calls.get(), 0);
        assert!(flow
            .copy(7, "edited".into(), |_| {
                calls.set(calls.get() + 1);
                Err("locked".into())
            })
            .is_err());
        assert_eq!(flow.raw.as_deref(), Some("raw"));
        assert_eq!(flow.confirmed.as_deref(), Some("edited"));
        assert_eq!(flow.step, Step::CopyFailed);
        flow.copy(7, "edited".into(), |text| {
            assert_eq!(text, "edited");
            calls.set(calls.get() + 1);
            Ok(())
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        assert!(flow
            .copy(7, "again".into(), |_| panic!("must not duplicate copy"))
            .is_err());
    }
    #[test]
    fn cancelled_or_stale_steps_never_run_side_effects() {
        let mut flow = LocalWorkflow::default();
        flow.begin_ocr(1);
        assert!(!flow.accept_ocr(2, "wrong".into()));
        assert!(flow.accept_ocr(1, "retained".into()));
        flow.cancel();
        assert!(flow
            .copy(1, "text".into(), |_| panic!("cancelled"))
            .is_err());
        assert_eq!(flow.raw.as_deref(), Some("retained"));
        flow.begin_ocr(3);
        flow.fail_ocr(3);
        assert_eq!(flow.step, Step::Failed);
        assert!(flow
            .copy(3, "text".into(), |_| panic!("not reviewed"))
            .is_err());
    }
}
