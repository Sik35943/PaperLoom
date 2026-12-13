# PaperLoom

PaperLoom 是用 Rust 和 GPUI 构建的原生学术 PDF 双语阅读器。PDF 解析、全文检索、翻译排版与导出都在进程内完成。Windows 用户可以直接运行 `paperloom.exe`。

[下载最新版本](https://github.com/Sik35943/PaperLoom/releases/latest) · [开源协议](LICENSE) · [第三方组件](NOTICE)

## 运行与数据目录

Windows x64 可下载 `PaperLoom-x64-setup.exe` 安装，或直接运行 `paperloom.exe`。在 Mac 的「关于本机」中查看芯片。Apple 芯片选 `PaperLoom-macos-arm64.dmg`，Intel 选 `PaperLoom-macos-x64.dmg`。打开磁盘映像后将 PaperLoom 拖到「应用程序」。macOS 版本仅使用本地签名，未经 Apple 公证，首次启动可能受到系统限制。

| 入口 | 适用场景 | 默认数据位置 |
| --- | --- | --- |
| `target/release/PaperLoom-x64-setup.exe` | Windows 原生安装包 | 用户应用数据目录 |
| `target/release/paperloom.exe` | Windows 原生单文件程序 | 用户应用数据目录 |
| `run-local.bat` | 在本项目中使用原生版 | 项目下的 `PaperLoomData` |

Windows 默认路径为 `%APPDATA%\com.paperloom.desktop\PaperLoomData`。若已选择自定义目录，程序读取 `bootstrap.json`。环境变量 `PAPERLOOM_DATA_DIR` 的优先级最高，批处理启动器会设置该变量。直接运行原生 EXE 可从设置迁移数据目录。

**首次打开旧库前请备份整个数据目录。** 程序会自动将数据库升级至版本 2。若需回退到 1.0，请恢复升级前的整库备份。

## 阅读与翻译

1. 从顶部导入 PDF 或文件夹，也可以把文件拖入窗口。文献按 SHA-256 去重。左侧支持中英文检索、置顶、文件夹、标签和阅读状态筛选。
2. 对照模式可左右或上下排列，拖动中线调整两边占比，双击恢复等分。两侧滚动条支持拖动和点击跳转。切到「仅原文」或「仅译文」后，可点「双页平铺」。用翻页按钮、方向键或 `PageUp` / `PageDown` 在 1–2、2–3、3–4 之间逐页移动，滚轮到页底后再滚动也会推进一页。`Ctrl` 加滚轮缩放，`Ctrl+0` 适宽，按空格拖动或使用鼠标中键平移。
3. 点击「翻译」按默认引擎翻译全文。要选范围或切换引擎，点击旁边的下拉箭头，选择免费翻译或 AI 批量精翻，两种方式均有公式保护选项。可以选「当前页」「从本页起」或输入 `1，3-5`。核对预计页数后点击「开始翻译」。引擎会被记住，页码和忽略缓存选项仅本次有效。翻译优先处理当前页，按批次更新预览。停止时保留已缓存的译文和上一次成功保存的文档。
4. 拖选原文或译文可跨行、跨段，按 `Ctrl+C` 复制。单击译文段落可查看对应原文。双击英文单词查词。`Alt+C` 开启跨页连翻。按 `Alt+S` 在原文上拖出矩形，可保存区域批注、识公式、解图表、译图文或重选。点击原文或译文上的图解徽章可弹出独立窗口。按住 `Ctrl` 滚轮缩放图片，放大后可拖动查看细节。
5. 进入「助手 → 笔记导图」，单击正文编辑已有行，或直接在格式栏下方输入新笔记。选中文字后可加粗、斜体、标记代码，标题、列表、任务和引用作用于整行。回车完成，编辑已有行时自动保存。点击图解缩略图打开独立窗口，点击页码回到出处。全屏导图支持拖动、缩放、折叠、双击编辑。选中节点后按 `Tab` 增加子节点或 `Delete` 删除分支。导出 SVG 会嵌入已关联的图表缩略图。
6. 「语料」可按生词、好句筛选，也可输入中文字词或英文前缀查找原文、译文、上下文和出处标题。点击「展开」查看完整条目。导出 Markdown 会写入当前筛选的所有结果。
7. 按 `Ctrl+F` 搜索文献库。按 `Esc` 清空检索，再按一次返回阅读。点击页码或按 `Ctrl+G` 跳页，输入页码后按回车。阅读区获得焦点时，`Home` 和 `End` 分别跳至首页与末页。
8. 问答输入框按回车发送，生成时可停止，已完成的回答可复制或摘录到笔记。清空对话前需确认，已摘录的笔记会保留。

## 配置 AI 服务

1. 在顶部「AI 接口」（窄窗口为「AI」）中点击「新增 API 渠道」。DeepSeek 用户可点「填入 DeepSeek 官方地址」。其他服务请填写提供商给出的 Base URL 和 API Key，名称留空会使用域名。仅本机回环地址可留空 Key。
2. 选择与服务匹配的请求格式。可直接粘贴完整接口地址，下方会预览实际生成地址。若服务要求 `/v1`，请保留版本路径。旧版 Gemini 渠道可继续使用。
3. 点击「获取模型列表」筛选模型，或手动输入模型 ID 并按回车。若列表接口不可用，仍可手动添加。「测试模型」只发送简短提示，不附带论文内容，可能产生少量费用。成功后可查看首段和总耗时。
4. 首次设置且所有场景均为空时，首个文本模型会分配给全文、划词与问答。识图需要支持图片输入的模型。按需调整分配后按 `Ctrl+S` 保存。关闭或切换渠道前会提示未保存的修改。

| 请求格式 | 填入的地址示例 | 实际生成地址 |
| --- | --- | --- |
| Chat Completions | `https://api.deepseek.com/v1` | `https://api.deepseek.com/v1/chat/completions` |
| Responses API | `https://example.org/v1` | `https://example.org/v1/responses` |
| Anthropic Messages | `https://example.org` | `https://example.org/v1/messages` |

AI 生成默认请求流式输出。问答、AI 选段翻译和图表解读可边接收边阅读。速读卡片和元数据需等完整结果通过校验，全文翻译按批次更新。若服务直接返回普通 JSON，结果会一次性显示。

## 存储和联网

- `library.db` 保存文献、分页正文、笔记、批注、对话、翻译缓存与渠道配置。备份 ZIP 包括数据库和文献文件，包含渠道配置。
- 每篇文献的 `papers/<sha256>/original.pdf` 用于阅读与导出。新译文只保存为 `trans_delta.zst`，新导入图表按需裁剪，用户保存的区域截图放在 `clips`。导出译文时按需嵌入中文字体子集。
- Windows 使用系统 PDF、OCR 和语音服务，识别语言取决于系统已安装的语言包。macOS 适配 CoreGraphics、Vision 和 AVSpeech，完整应用尚待 macOS 实机验证。
- 导入后可按 DOI 或 arXiv 编号在后台查询元数据。免费翻译、词典、AI 问答与图解会将相关内容发给对应服务。阅读已入库文献、本地检索、笔记与备份可离线使用。

## 开发与验证

项目使用稳定版 Rust。Windows 需要 MSVC C++ Build Tools 和 Windows SDK。PowerShell 脚本优先使用 `.toolchain` 下的本地 Rust 工具链，否则使用系统 Cargo。制作安装包还需安装 NSIS，可将 `makensis.exe` 加入 PATH，或将完整的 NSIS 目录放在 `.toolchain/nsis/`。

```powershell
.\build-local-fast.ps1
.\run-local.bat
.\build-windows.ps1 -SkipBuild
```

常规 Cargo 命令也可直接运行。

```sh
cargo test --workspace --locked
cargo build --release --locked --bin paperloom
```

测试使用临时数据库、动态生成的 PDF 和本机模拟服务，运行时不需要真实文献库或 API Key。

`core/` 包含数据库、PDF、翻译、导出、目录管理和导图布局。`ui/` 包含 GPUI 窗口和阅读交互。`assets/icons/` 存放 Windows 和 macOS 的打包图标。

[GitHub Actions](.github/workflows/release.yml) 手动运行时只测试和打包。推送与 `Cargo.toml` 版本一致的 `v*` 标签后，三个平台全部通过才会发布 Release。带注释标签的正文用作更新说明，工作流自动附上四个文件的 SHA-256 校验值。

## 界面示例

以下是本地离线样本的原生版渲染结果。论文及图片来源见 [NOTICE](NOTICE)。

![配置服务地址、密钥、请求格式及模型](docs/screenshots/native-provider.png)

![确认翻译引擎、范围和页数](docs/screenshots/native-translation-menu.png)

![原文、译文和按需图表缩略图](docs/screenshots/native-reader.png)

![跨行选择与译文联动](docs/screenshots/native-selection.png)

![原生交互导图](docs/screenshots/native-map.png)

![独立图解窗口](docs/screenshots/native-figure.png)
