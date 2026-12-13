PRAGMA foreign_keys = ON;

-- API 渠道配置
CREATE TABLE IF NOT EXISTS api_providers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    format TEXT CHECK(format IN ('openai', 'responses', 'gemini', 'anthropic')) NOT NULL,
    base_url TEXT NOT NULL,
    api_key TEXT NOT NULL,
    enabled_models TEXT NOT NULL DEFAULT '[]',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 场景模型路由与全局设置（key-value）
CREATE TABLE IF NOT EXISTS app_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- 无限级文件夹树
CREATE TABLE IF NOT EXISTS folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    parent_id INTEGER REFERENCES folders(id) ON DELETE CASCADE,
    sort_order INTEGER DEFAULT 0
);

-- 文献主表
CREATE TABLE IF NOT EXISTS papers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    file_hash TEXT UNIQUE NOT NULL,
    folder_id INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    title TEXT NOT NULL,
    authors TEXT DEFAULT '[]',
    journal TEXT DEFAULT '',
    year INTEGER,
    doi TEXT DEFAULT '',
    arxiv_id TEXT DEFAULT '',
    abstract TEXT DEFAULT '',
    full_text TEXT DEFAULT '',
    page_count INTEGER DEFAULT 0,
    last_page INTEGER DEFAULT 1,
    read_status TEXT CHECK(read_status IN ('unread', 'reading', 'done')) DEFAULT 'unread',
    is_pinned INTEGER DEFAULT 0,
    figures_json TEXT DEFAULT '[]',
    ai_summary TEXT DEFAULT '',
    trans_status TEXT CHECK(trans_status IN ('none', 'running', 'done', 'error', 'cancelled')) DEFAULT 'none',
    trans_progress INTEGER DEFAULT 0,
    trans_error TEXT DEFAULT '',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 按页文本存储（支持 AI [Page N] 引用及超长文献按页检索上下文）
CREATE TABLE IF NOT EXISTS paper_pages (
    paper_id INTEGER NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    page_no INTEGER NOT NULL,
    text TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (paper_id, page_no)
);

-- 多标签
CREATE TABLE IF NOT EXISTS tags (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT UNIQUE NOT NULL
);

CREATE TABLE IF NOT EXISTS paper_tags (
    paper_id INTEGER REFERENCES papers(id) ON DELETE CASCADE,
    tag_id INTEGER REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (paper_id, tag_id)
);

-- 高亮、下划线与区域截图批注（归一化坐标 0~1）
CREATE TABLE IF NOT EXISTS annotations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    paper_id INTEGER NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    page INTEGER NOT NULL,
    type TEXT CHECK(type IN ('highlight', 'underline', 'area')) NOT NULL DEFAULT 'highlight',
    side TEXT CHECK(side IN ('original', 'translated')) NOT NULL DEFAULT 'original',
    rects TEXT NOT NULL,
    color TEXT DEFAULT '#FFE066',
    quote TEXT DEFAULT '',
    comment TEXT DEFAULT '',
    img_path TEXT DEFAULT '',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 随篇笔记（单一 Markdown 源，驱动编辑器与交互式思维导图，支持 pl:// 双向定位）
CREATE TABLE IF NOT EXISTS notes (
    paper_id INTEGER PRIMARY KEY REFERENCES papers(id) ON DELETE CASCADE,
    content TEXT DEFAULT '',
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 科研笔记模板
CREATE TABLE IF NOT EXISTS note_templates (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT UNIQUE NOT NULL,
    content TEXT NOT NULL,
    is_builtin INTEGER DEFAULT 0
);

-- AI 边读边问持久化聊天记录
CREATE TABLE IF NOT EXISTS chat_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    paper_id INTEGER NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    role TEXT CHECK(role IN ('user', 'assistant')) NOT NULL,
    content TEXT NOT NULL,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 学科与自定义术语表
CREATE TABLE IF NOT EXISTS glossary (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    term TEXT UNIQUE NOT NULL,
    translation TEXT NOT NULL,
    domain TEXT DEFAULT 'custom'
);

-- 单词本与好句语料库
CREATE TABLE IF NOT EXISTS corpus (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    type TEXT CHECK(type IN ('word', 'sentence')) NOT NULL,
    source_text TEXT NOT NULL,
    phonetic TEXT DEFAULT '',
    translation TEXT NOT NULL,
    context_sentence TEXT DEFAULT '',
    paper_id INTEGER REFERENCES papers(id) ON DELETE SET NULL,
    page INTEGER,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- 中英文 FTS5 全文检索引擎（trigram 分词兼顾中文与英文子串）
CREATE VIRTUAL TABLE IF NOT EXISTS papers_fts USING fts5(
    paper_id UNINDEXED,
    title,
    authors,
    abstract,
    full_text,
    note_content,
    tokenize='trigram'
);

-- 按页 FTS5 索引（超长文献按页召回相关段落）
CREATE VIRTUAL TABLE IF NOT EXISTS paper_pages_fts USING fts5(
    paper_id UNINDEXED,
    page_no UNINDEXED,
    text,
    tokenize='trigram'
);

-- 内置默认设置
INSERT OR IGNORE INTO app_settings (key, value) VALUES
    ('trans_concurrency', '3'),
    ('skip_references', 'true'),
    ('ocr_scanned', 'true'),
    ('theme', 'light');

-- 内置科研笔记模板
INSERT OR IGNORE INTO note_templates (name, content, is_builtin) VALUES
(
    '经典论文精读模板',
    '# 论文精读笔记

## 1. 研究背景与痛点
- 现有方法的核心瓶颈是什么？
- 本文要解决的具体研究问题：

## 2. 核心方法与创新点
- 整体框架与关键模块：
- 关键公式 / 算法直觉：
- 与基线方法的本质区别：

## 3. 实验设计与主要结论
- 数据集与评估指标：
- 主实验结果与消融实验结论：
- 关键图表摘录：

## 4. 局限性与个人启发
- 本文的不足 / 假设边界：
- 可借鉴到我当前课题的思路：
',
    1
),
(
    '组会汇报框架',
    '# 组会文献汇报

## 基本信息
- 题目 / 期刊年份 / 核心定位：

## 一句话总结
- 本文提出了 ______，在 ______ 任务上解决了 ______ 问题。

## Motivation（为什么做）
- 痛点 1：
- 痛点 2：

## Method（怎么做）
- 步骤 1：
- 步骤 2：

## Experiments（效果如何）
- 核心对比结论：
- 消融验证要点：

## Takeaway & 讨论问题
- 值得跟进的点：
- 存疑待讨论：
',
    1
),
(
    '综述与方法对比模板',
    '# 文献对比卡片

## 归类维度
- 所属细分方向：
- 核心范式：

## 关键技术特征
- 输入 / 输出形式：
- 核心假设：
- 计算复杂度 / 工程成本：

## 优缺点速评
- 优势：
- 局限：
- 可直接引用的表述（Related Work）：
',
    1
);
