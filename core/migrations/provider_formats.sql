CREATE TABLE api_providers_new (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    format TEXT CHECK(format IN ('openai', 'responses', 'gemini', 'anthropic')) NOT NULL,
    base_url TEXT NOT NULL,
    api_key TEXT NOT NULL,
    enabled_models TEXT NOT NULL DEFAULT '[]',
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
);
INSERT INTO api_providers_new (id, name, format, base_url, api_key, enabled_models, created_at)
    SELECT id, name, format, base_url, api_key, enabled_models, created_at FROM api_providers;
DROP TABLE api_providers;
ALTER TABLE api_providers_new RENAME TO api_providers;
