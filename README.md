<div align="center">

<img src="src-tauri/icons/128x128@2x.png" alt="PaperLoom Logo" width="88" height="88" />

# PaperLoom

**纯本地、零云端、开源免费的桌面端英文学术文献管理与双语精读客户端**

[![License: AGPL v3](https://img.shields.io/badge/License-AGPL_v3-indigo.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-4f46e5.svg)](#安装与使用)
[![Tauri v2](https://img.shields.io/badge/Built%20with-Tauri%20v2%20%2B%20React%2019-6366f1.svg)](#技术架构)
[![Local-First](https://img.shields.io/badge/Data-100%25%20Local%20SQLite-0d9488.svg)](#数据安全与隐私)

*无需账号登录 · 无需上传云端 · 不绑定单一 AI 厂商 · 原位保留公式图表排版 · 开箱即用*

</div>

---

## ✨ 界面预览

### 1. 极速原位排版翻译 + 双屏同步对照 + AI 五维速读
左侧英文原文与右侧中文译文 **1:1 保持原有版式、数学公式与图表位置**，支持左右/上下双视图切换、双向同步滑动、跨屏选中联动高亮，以及右侧一键 AI 文献速读与持久化全文问答：

![双屏原位翻译与 AI 速读](docs/screenshots/01-dual-reader.png)

### 2. PDF 原图悬浮标记 + 可缩放 Pop-out 后台图表深度解读
入库自动裁剪全部图表与图注，在 PDF 原图右上角生成轻量标记；点击弹出可自由拖动与缩放的独立对话窗（图片支持内联缩放与灯箱大图），支持**关闭窗口后台继续解读**、**一键批量全部解读**，所有解读与多轮追问永久本地保存：

![可缩放图表解读与多轮追问](docs/screenshots/02-figure-popout.png)

### 3. 单源 Markdown 笔记 ↔ 多彩交互式全屏思维导图（双向定位）
同一份笔记一键切换「富文本 / Markdown 源码 / 多彩树状思维导图」，支持全屏展开、滚轮缩放、节点折叠、双击改字、`Tab` 增枝、`SVG` 导出，以及点击节点内的 `P.N` 锚点一键跳回 PDF 原页：

![全屏交互式思维导图](docs/screenshots/03-mindmap-fullscreen.png)

### 4. 通用多厂商 AI 接口管理与四路场景自由路由
不绑定任何商业接口，自由填写任意 API Base URL、选择兼容协议（OpenAI 兼容 / Google Gemini 原生 / Anthropic 原生）、自动拉取或手动添加模型，并按四大功能场景灵活分配最合适的模型：

![通用 AI 接口配置](docs/screenshots/04-api-settings.png)

---

## 🚀 核心功能特性

### 1. 原位排版翻译与双语精读
* **三档本地原位翻译引擎**：
  * **⚡ 极速免费原位翻译（默认）**：基于并发批处理与共享思源宋体子集化，24 页英文顶刊论文约 **3~10 秒**出整篇，自动保护矩阵公式、矢量图表与侧边旋转文字；
  * **✨ AI 批量原位精翻**：按页打包调用你自定义的 LLM，自动挂载命中术语表；
  * **🎯 BabelDOC 深度精排**：保留复杂行内公式与扫描件 `RapidOCR` 离线兜底。
* **双屏协同交互**：左右/上下双视图一键切换、中间分割线自由拖拽（双击复原 `50:50`）、`Ctrl+滚轮`/双指捏合无级缩放、`空格+左键`/中键抓手拖动画布、双向同步滚动（支持临时解锁）、**跨屏选中实时紫色联动高亮**，选中译文直接 0ms 反查英文原文。
* **毫秒级划词 / 查词 / 连翻 / 截图公式**：
  * 划句默认 **⚡ 极速引擎（~0.5 秒出译文）**，弹窗左上角一键切 **✨ AI 精翻**；
  * 双击单词 **~0.2 秒**出音标、词性、释义与发音朗读，支持一键 AI 学科语境精讲；
  * **跨页连翻（`Alt+C`）**：分段划选跨页/跨栏长句自动去断词拼接翻译；
  * **截图多模态识图（`Alt+S`）**：框选复杂公式、图表或扫描乱码区，流式输出 `KaTeX` 渲染公式与解释，支持一键复制 LaTeX。

### 2. 纯本地文献库管理
* **拖拽导入与自动去重**：支持批量拖入 PDF 文件或整个文件夹，按 SHA-256 自动去重归档。
* **三级元数据自动抓取**：正则识别 DOI（CrossRef）→ arXiv ID（arXiv API）→ AI 结构化兜底提取，支持手动编辑。
* **多维组织与中英文全文检索**：无限级嵌套文件夹、多标签筛选、置顶、阅读进度与上次页码记忆、内置 SQLite FTS5 (`trigram`) 中英文毫秒级全局检索（覆盖标题、作者、摘要、全文与笔记）。
* **完全数据自主**：支持自定义本地数据目录（方便自行放入同步盘）、一键打包整库 `.zip` 备份、导出纯译文 PDF / Markdown 笔记 / 思维导图 SVG / 术语表 JSON。

### 3. AI 辅助阅读与后台图表解读
* **AI 文献速读**：一键生成「研究背景 / 核心痛点 / 提出方法 / 实验结论 / 局限边界」五张结构化卡片并本地缓存，支持一键导入笔记/思维导图。
* **持久化边读边问**：超长文献按页 FTS5 自动召回相关页注入上下文，回答中 `[Page N]` 可点击直达原页，内置 6 个科研快捷提问模板。
* **后台图表解读与批量全部解读**：自动提取论文所有 `Figure / Table`，支持 PDF 原图右上角悬浮标记、`正在解读` 状态锁、关闭窗口后台续跑、可缩放 Pop-out 多轮视觉追问，以及一键「全部解读」。

### 4. 高亮批注、笔记导图与写作语料库
* **多色高亮与区域批注**：5 色高亮、下划线、连续高亮锁定（连标）模式、区域框选截图批注，归一化坐标 `[0, 1]` 保证任意缩放零漂移。
* **随篇笔记 ↔ 思维导图**：内置 3 套科研笔记模板（支持自建），划词/批注/图解一键摘录并携带 `pl://jump` 双向定位锚点。
* **生词本与好句语料库**：分类收藏高频生词与地道学术句，每条记录绑定出处文献与页码，点击一键打开并跳回原页。

---

## 📦 安装与使用（面向科研人员与师生）

### 方式一：直接下载安装包（推荐）
前往本仓库右侧 **[Releases](../../releases)** 页面下载对应系统的离线安装包：
* **Windows (x64)**：`PaperLoom_x.y.z_x64-setup.exe`
  * 双击安装完成后，桌面与开始菜单会自动创建 **PaperLoom** 快捷方式，直接双击图标即可启动（内置全部离线模型与中文字体，无需安装 Python 或其他运行环境）。
* **macOS (Apple Silicon / Intel)**：`PaperLoom_x.y.z_aarch64.dmg` / `PaperLoom_x.y.z_x64.dmg`
  * 打开 `.dmg` 将 **PaperLoom** 拖入「应用程序」文件夹即可使用。

### 方式二：首次使用 3 步上手
1. 打开 **PaperLoom**，直接将英文 PDF 文献（或整个文献文件夹）拖入窗口；
2. 点击顶部 **「⚡ 极速全文翻译」**，数秒后即可在双屏对照视图中同步阅读中英文；
3. 如需使用 AI 速读、边读边问、图表深度解读与截图公式识别，点击右上角 **「AI 接口」**，填入任意 OpenAI 兼容 / Gemini / Anthropic 地址与密钥，点击「自动获取模型列表」勾选保存并分配场景即可。

---

## ⌨️ 常用快捷键

| 快捷键 | 功能 |
| :--- | :--- |
| `Ctrl + 滚轮` / 双指捏合 | 自由无级缩放 PDF（`50% ~ 300%`） |
| `Ctrl + =` / `Ctrl + -` / `Ctrl + 0` | 放大 / 缩小 / 一键适应窗口宽度 |
| `按住空格 + 左键拖动` / `鼠标中键拖动` | 抓手模式自由上下左右拖动画布 |
| `Alt + C` | 开启 / 关闭跨页「连翻」累加模式 |
| `Alt + S` | 开启框选「截图识图 / 公式 OCR」 |
| `Esc` | 取消框选或退出全屏思维导图 |
| 导图内 `双击` / `Tab` / `Delete` | 原地改字 / 添加子节点 / 删除节点 |

---

## 🛠️ 开发者构建与自动发布指南

### 本地环境要求
* Node.js `>= 20`
* Rust 稳定版工具链（Windows 需 Visual Studio C++ Build Tools）
* Python `3.12` + `uv`

### 本地快速运行与编译（Windows）
```powershell
# 1. 安装前端依赖
npm install

# 2. 初始化 Python 3.12 引擎环境并构建离线 Sidecar（首次需要）
cd sidecar-py
uv venv --python 3.12 .venv
uv pip install --python .venv\Scripts\python.exe -e .
.venv\Scripts\python.exe build_sidecar.py
.venv\Scripts\python.exe verify_build.py
cd ..

# 3. 本地快速编译 paperloom.exe（跳过耗时的安装包压缩，约 15~20 秒）
.\build-local-fast.ps1

# 4. 免安装本地启动测试（数据隔离在当前目录 PaperLoomData/ 下）
.\run-local.bat
```

### GitHub Actions 自动构建双端 Release 安装包
仓库已内置 [`.github/workflows/release.yml`](.github/workflows/release.yml)，支持自动在云端同时编译打包 **Windows x64 (`.exe`)** 与 **macOS (`.dmg`)** 离线安装包并发布到 GitHub Releases：

```bash
git tag v1.0.0
git push origin v1.0.0
```
也可在 GitHub 仓库的 **Actions → Release PaperLoom → Run workflow** 中手动触发一键构建。

---

## 🏗️ 技术架构

```text
PaperLoom/
├── src/                        # React 19 + TypeScript + Tailwind CSS v4 + Zustand 前端
│   ├── components/Layout/      # 顶部工具栏与四区可拖拽桌面布局
│   ├── components/Library/     # 文献库、无限级文件夹树、标签与元数据管理
│   ├── components/Reader/      # 双屏 PDF.js 阅读器、联动高亮、划词/截图、Pop-out 图解
│   ├── components/RightPanel/  # AI 速读问答、图表一览、TipTap 笔记、交互式思维导图、语料库
│   └── components/Settings/    # 通用三协议 AI 渠道、术语表、本地存储与备份设置
├── src-tauri/                  # Tauri v2 (Rust) 原生层
│   ├── migrations/001_init.sql # SQLite + FTS5 (trigram) 建表与内置模板
│   └── src/                    # db.rs / fs_manager.rs / http_proxy.rs / sidecar.rs
├── sidecar-py/                 # Python 3.12 本地 PDF 解析与原位翻译引擎
│   ├── main.py                 # 二进制 UTF-8 帧隔离 JSON-RPC 调度入口
│   ├── fast_inplace.py         # 极速并发批量原位翻译 + blocks_map.json 段落对齐
│   ├── translator.py           # BabelDOC 深度精排 + RapidOCR 扫描件兜底
│   └── ingest.py               # DOI/arXiv 元数据提取 + DocLayout-YOLO 图表裁剪
└── .github/workflows/          # Windows + macOS 跨平台 Release 自动构建流水线
```

---

## 🔒 数据安全与开源协议

* **100% 本地优先**：所有 PDF、批注、笔记、对话历史与 API 密钥均保存在你本机的 `PaperLoomData/`（单文件 `library.db` + `papers/`），程序无任何账号体系、云端遥测或后台数据上传；仅在你主动触发 AI 功能时向你自行配置的 API 地址发送请求。
* **开源协议**：本项目基于 **GNU Affero General Public License v3.0 (AGPL-3.0)** 协议开源（详见 [`LICENSE`](LICENSE) 与 [`NOTICE`](NOTICE)）。
  * 任何个人、学生、教师和科研团队均可**完全免费使用、学习与修改**；
  * 任何第三方若基于本项目源码进行二次开发、分发或部署在线商业服务，**必须遵循 AGPL-3.0 协议向用户公开完整对应源代码**，有效防止闭源套壳商用。

---

## 🙏 致谢

感谢以下优秀开源项目与标准字体为 PaperLoom 提供基石：
[Tauri](https://tauri.app) · [PDF.js](https://mozilla.github.io/pdf.js) · [BabelDOC](https://github.com/funstory-ai/BabelDOC) · [PyMuPDF](https://github.com/pymupdf/PyMuPDF) · [RapidOCR](https://github.com/RapidAI/RapidOCR) · [TipTap](https://tiptap.dev) · [KaTeX](https://katex.org) · [Source Han Fonts](https://github.com/adobe-fonts/source-han-serif)

> 文档预览截图中的示范文献为遵循 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 开放获取协议发表的学术论文：Li et al. (2026), *Geophysical Journal International*, 246, 1–24 (`https://doi.org/10.1093/gji/ggag186`)。
