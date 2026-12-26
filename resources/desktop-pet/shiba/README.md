# 内置柴犬

原始模型来自 [Quaternius · Ultimate Animated Animal Pack](https://quaternius.com/packs/ultimateanimatedanimals.html)，通过作者官网 Download 按钮链接的[公开文件夹](https://drive.google.com/drive/folders/1uJ3N5HfB7jKTseJUNQr3N4YaN0UuEtHk?usp=sharing)下载，获取日期 2026-12-26。

- 原件 `ShibaInu.gltf`：2,894,445 字节，自包含 glTF 2.0，无外部贴图。
- SHA256：`3236979b94a840eb72d9ce091b1361da327a96f5ce068e666680297480f30f6b`。
- 46 根蒙皮骨骼、1,950 三角形、6 个纯色材质。
- 附带作者原始 CC0 文件 `License.txt`，作为开发来源记录；界面没有素材协议或署名流程。

原件有 12 段动画：Attack、Death、Eating、Gallop、Gallop_Jump、Idle、Idle_2、Idle_2_HeadLow、Idle_HitReact1、Idle_HitReact2、Jump_ToIdle、Walk。**没有坐下或睡眠片段**，程序中的这些行为由本项目独立的骨骼姿态、双骨 IK 和过渡实现。

`platform-win32/src/cat_cursor/model.rs` 读取这个固定内置资源；`engine.rs` 处理输入与行为；`mesh_gpu.rs` 负责 GPU 蒙皮、光照与阴影；`gpu.rs` 同时服务桌面和原生预览。未来增加其他动物时替换资源与骨骼/动作映射，不需要改动输入观察、截图暂停或光标守护。当前仅开放这一只狗，没有文件夹导入或素材包协议。
