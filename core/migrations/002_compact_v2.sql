-- Executed inside an IMMEDIATE transaction. Rust copies each document before
-- removing the v1 source tables. Explicit IDs keep FTS rowids stable over VACUUM.
DROP TABLE IF EXISTS papers_fts;
DROP TABLE IF EXISTS paper_pages_fts;
ALTER TABLE paper_pages RENAME TO pages_v1;
CREATE TABLE paper_pages (
    id INTEGER PRIMARY KEY,
    paper_id INTEGER NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    page_no INTEGER NOT NULL,
    text_zstd BLOB NOT NULL,
    page_layout_zstd BLOB,
    UNIQUE(paper_id,page_no)
);
-- Positive rowids index metadata, negative rowids index independent note edits.
CREATE VIRTUAL TABLE papers_meta_fts USING fts5(
    title, authors, journal, doi, arxiv_id, abstract, note_content,
    content='', contentless_delete=1, tokenize='unicode61', prefix='3'
);
-- FTS maintenance for small note transactions is amortized across segments.
INSERT INTO papers_meta_fts(papers_meta_fts,rank) VALUES ('automerge', 8);
CREATE VIRTUAL TABLE paper_pages_fts USING fts5(
    text, content='', contentless_delete=1, tokenize='unicode61', prefix='2 3'
);
CREATE TRIGGER paper_page_cleanup AFTER DELETE ON paper_pages BEGIN
    DELETE FROM paper_pages_fts WHERE rowid=old.id;
END;
CREATE TRIGGER paper_meta_cleanup AFTER DELETE ON papers BEGIN
    DELETE FROM papers_meta_fts WHERE rowid IN (old.id,-old.id);
END;
CREATE TABLE translation_cache (
    bucket_hash INTEGER NOT NULL, text_hash INTEGER NOT NULL,
    zh_zstd BLOB NOT NULL, updated_at INTEGER NOT NULL,
    PRIMARY KEY (bucket_hash,text_hash)
) WITHOUT ROWID;
CREATE TABLE figure_state (
    paper_id INTEGER NOT NULL REFERENCES papers(id) ON DELETE CASCADE,
    fig_id TEXT NOT NULL, chat TEXT, caption_zh TEXT,
    PRIMARY KEY (paper_id,fig_id)
) WITHOUT ROWID;
CREATE INDEX idx_papers_list ON papers(is_pinned DESC,created_at DESC,id DESC);
CREATE INDEX idx_papers_folder_status ON papers(folder_id,read_status);
CREATE INDEX idx_folder_parent ON folders(parent_id);
CREATE INDEX idx_paper_tags_tag ON paper_tags(tag_id,paper_id);
CREATE INDEX idx_annotations_paper_page ON annotations(paper_id,page,side);
CREATE INDEX idx_chat_paper ON chat_messages(paper_id,id);
CREATE INDEX idx_corpus_kind_created ON corpus(type,created_at DESC);
