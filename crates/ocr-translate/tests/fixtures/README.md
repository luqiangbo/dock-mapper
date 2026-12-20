# OCR inference fixture

ocr-sample.png is a locally rendered real PNG (700 x 310), created with Windows System.Drawing and Microsoft YaHei 36pt. It contains three rows: `DockMapper OCR`, `本地文字识别测试`, `2026`. No external image or OCR mock is used. The ignored integration test loads the bundled detector, recognizer and dictionary, checks recognizable content and validates physical-pixel bounds. The English suffix is not asserted as perfect; see docs/M1_REPORT.md for actual output.


# QR fixture

`qr-hello-world.png` contains two real QR codes encoding `Hello` and `World`.
Source: [quircs tests/data/Hello+World.png](https://github.com/dignifiedquire/quircs/blob/master/tests/data/Hello%2BWorld.png), upstream Git blob `b54b51e7cbfab0191b636a5a80f0f41a5367ac7d`.
The upstream permission notice is preserved in `qr-fixture-LICENSE.txt`.
