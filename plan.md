# PaperLoom 工程架构与实施文档（Windows x64 纯本地完整离线版）

纯本地 Windows 桌面端英文学术文献管理与双语阅读客户端。无云端同步、无账号体系、不开浏览器端口，所有文献、批注、笔记、对话与本地版面模型全量存储在用户本机，支持通用多厂商 AI 接口与原位排版保留翻译。

---

## 1. 技术栈与运行架构

| 层级 | 技术选型 | 核心职责 |
| :--- | :--- | :--- |
| **桌面外壳 & 系统层** | **Tauri v2 (Rust, `x86_64-pc-windows-msvc`)** | 原生 Windows 窗口与 WebView2、拖拽导入、SHA-256 去重、统一 `rusqlite`（bundled + WAL 模式）操作 SQLite、Windows Job Object (`KILL_ON_JOB_CLOSE`) 托管 Sidecar 进程树、Rust `reqwest` HTTP/SSE 代理绕过 CORS |
| **前端 UI & 阅读层** | **React 19 + TypeScript + Vite + Tailwind CSS v4 + Zustand** | 多标签页双语阅读、双屏 `pdfjs-dist`（±2 页窗口化渲染 + TOC 大纲 + 左右/上下双视图 + 可解锁同步滚动 + 跨屏选中联动高亮 + 抓手平移 + `Ctrl+滚轮` 自由缩放）、双引擎划词/查词/跨页连翻、截图公式 OCR、PDF 原图悬浮标记 + 可缩放 Pop-out 后台图表解读对话、TipTap Markdown 笔记、交互式贝塞尔树状思维导图、`KaTeX` 渲染 |
| **本地 PDF 引擎 Sidecar** | **Python 3.12 (`uv`) + PyInstaller `--onedir`** | 冻结为独立目录打包进安装包；集成自研 **极速原位引擎**（`PyMuPDF` 批量并发翻译 + 段落坐标对齐索引 `blocks_map.json`）、**`BabelDOC`** 深度公式精排、**`DocLayout-YOLO` ONNX** 图表裁剪与 **`RapidOCR` ONNX** 扫描件兜底 |
| **本地数据库** | **SQLite + FTS5 (`tokenize='trigram'`)** | 单文件 `library.db` 存储文献元数据、按页全文、目录树、标签、批注、笔记、模板、AI 对话历史、术语表、语料库、API 配置及中英文全文检索索引 |

---

## 2. 本地目录结构（`PaperLoomData/`）

```text
PaperLoomData/
├── library.db                    # SQLite 单文件主库（WAL 模式）
├── babeldoc_home/                # 本地离线模型与字体缓存
├── fast_trans_cache/             # 极速原位翻译分桶缓存
└── papers/
    └── {file_hash}/
        ├── original.pdf          # 原版英文 PDF
        ├── translated.pdf        # 原位中文译文 PDF
        ├── blocks_map.json       # 1:1 段落坐标对照索引（驱动双屏联动选中）
        ├── figures/              # 自动裁剪图表（fig_1.png, tab_1.png...）
        └── clips/                # 区域框选图片批注
```

---

## 3. 核心功能模块

1. **通用 AI 接口与四路场景分配**：支持 OpenAI 兼容 / Google Gemini 原生 / Anthropic 原生三种协议；支持自动获取模型列表 + 手动录入兜底 + 视觉能力与推理模型 `temperature` 标记；按「全文翻译 / 划词精翻 / 截图视觉 / 速读问答」四路独立分配模型。
2. **极速原位翻译与双语阅读**：支持 3~10 秒极速原位翻译、AI 批量原位精翻与 BabelDOC 深度公式精排三档引擎；支持左右/上下双屏对照、双向同步滑动、跨屏选中实时紫色高亮联动与译文反查原文；支持划词双引擎（毫秒极速 / AI 学术精翻）、双击有道极速词典、跨页连翻（`Alt+C`）与截图多模态公式识别（`Alt+S`）。
3. **本地文献管理**：拖拽批量导入、SHA-256 去重、DOI/arXiv/AI 三级元数据自动抓取、无限级文件夹树、多标签、中英文 FTS5 全局检索、自定义数据目录迁移与整库 `.zip` 备份。
4. **AI 速读、后台图表解读、笔记与交互式思维导图**：五维速读卡片、持久化边读边问（`[Page N]` 点击跳转）、PDF 原图悬浮标记 + 可缩放 Pop-out 后台图表解读对话与一键「全部解读」、高亮/下划线/区域批注、单源 Markdown 笔记与多彩交互式树状思维导图（`pl://` 双向定位回 PDF 原页 + 全屏导图 + SVG 导出）、生词本与好句语料库。
