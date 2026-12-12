# OCR inference fixture

ocr-sample.png is a locally rendered real PNG (700 x 310), created with Windows System.Drawing and Microsoft YaHei 36pt. It contains three rows: `DockMapper OCR`, `本地文字识别测试`, `2026`. No external image or OCR mock is used. The ignored integration test loads the bundled detector, recognizer and dictionary, checks recognizable content and validates physical-pixel bounds. The English suffix is not asserted as perfect; see docs/M1_REPORT.md for actual output.
