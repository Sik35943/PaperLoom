use super::*;
use serde_json::{json, Value};

pub const ROUTES: [(&str, &str); 4] = [
    ("全文", "route_full_trans"),
    ("划词", "route_selection_trans"),
    ("视觉", "route_vision_ocr"),
    ("问答", "route_ai_chat"),
];

pub fn model_id(raw: &Value) -> Option<&str> {
    raw.as_str()
        .or_else(|| raw["id"].as_str())
        .filter(|id| !id.trim().is_empty())
}

pub fn options(models: &[Value], id: &str) -> (bool, bool) {
    let saved = models.iter().find(|entry| model_id(entry) == Some(id));
    let name = id.to_ascii_lowercase();
    let vision = saved
        .and_then(|v| v["vision"].as_bool())
        .unwrap_or_else(|| {
            [
                "gpt-4o",
                "gpt-4.1",
                "gpt-4.5",
                "gpt-5",
                "o3",
                "o4",
                "gemini-1.5",
                "gemini-2",
                "gemini-3",
                "gemini-4",
                "claude-3",
                "claude-4",
                "claude-sonnet",
                "claude-opus",
                "claude-haiku",
                "vision",
                "-vl",
                "pixtral",
                "glm-4v",
                "internvl",
            ]
            .iter()
            .any(|hint| name.contains(hint))
        });
    let no_temp = saved
        .and_then(|v| v["disable_temp"].as_bool())
        .unwrap_or_else(|| {
            let suffix = name.rsplit('/').next().unwrap_or_default();
            ["o1", "o3", "o4", "gpt-5", "deepseek-reasoner"]
                .iter()
                .any(|s| suffix.starts_with(s))
        });
    (vision, no_temp)
}

pub fn routes(settings: &HashMap<String, String>, provider: Option<i64>, model: &str) -> [bool; 4] {
    ROUTES.map(|(_, key)| {
        let Some(id) = provider else {
            return !settings.contains_key(key);
        };
        settings
            .get(key)
            .and_then(|v| serde_json::from_str::<Value>(v).ok())
            .is_some_and(|r| r["provider_id"] == id && r["model_id"] == model)
    })
}

impl Database {
    /// Change only the selected model. Enabling a route replaces its previous
    /// assignment. Disabling it clears it only if it is still ours.
    pub fn save_model(
        &self,
        mut input: UpsertProviderInput,
        model: &str,
        vision: bool,
        no_temp: bool,
        enabled: [bool; 4],
    ) -> Result<ApiProvider, String> {
        if model.trim().is_empty() {
            return Err("请填写模型 ID".into());
        }
        let mut writer = self.conn.lock().map_err(err)?;
        let tx = writer.transaction().map_err(err)?;
        let mut models: Vec<Value> = if let Some(id) = input.id {
            let stored: String = tx
                .query_row(
                    "SELECT enabled_models FROM api_providers WHERE id=?",
                    [id],
                    |r| r.get(0),
                )
                .map_err(err)?;
            serde_json::from_str(&stored).map_err(err)?
        } else {
            Vec::new()
        };
        let next = json!({"id":model, "vision":vision, "disable_temp":no_temp});
        if let Some(current) = models.iter_mut().find(|v| model_id(v) == Some(model)) {
            if current.is_object() {
                current["vision"] = vision.into();
                current["disable_temp"] = no_temp.into();
            } else {
                *current = next;
            }
        } else {
            models.push(next);
        }
        input.enabled_models = json!(models).to_string();
        let provider = Self::store_provider(&tx, input)?;
        let route = json!({"provider_id":provider.id,"model_id":model});
        for ((_, key), active) in ROUTES.into_iter().zip(enabled) {
            if active {
                tx.execute(
                    "INSERT OR REPLACE INTO app_settings(key,value) VALUES(?,?)",
                    params![key, route.to_string()],
                )
                .map_err(err)?;
            } else {
                tx.execute("DELETE FROM app_settings WHERE key=?1 AND CASE WHEN json_valid(value) THEN json_extract(value,'$.provider_id')=?2 AND json_extract(value,'$.model_id')=?3 ELSE 0 END", params![key,provider.id,model]).map_err(err)?;
            }
        }
        tx.commit().map_err(err)?;
        Ok(provider)
    }

    /// Save provider metadata, optional edited model flags, and all 4 scene route
    /// assignments atomically in a single transaction.
    /// Each route entry is `Some((provider_id_or_current, model_id))` or `None` to clear.
    pub fn save_provider_and_routes(
        &self,
        mut input: UpsertProviderInput,
        edited_model: Option<(&str, bool, bool)>,
        assignments: [Option<(Option<i64>, String)>; 4],
    ) -> Result<ApiProvider, String> {
        let mut writer = self.conn.lock().map_err(err)?;
        let tx = writer.transaction().map_err(err)?;
        // An explicit list is the entire draft, including additions and removals.
        // Empty input retains the previous incremental editing API.
        let mut models: Vec<Value> = if !input.enabled_models.trim().is_empty() {
            serde_json::from_str(&input.enabled_models).map_err(err)?
        } else if let Some(id) = input.id {
            let stored: String = tx
                .query_row(
                    "SELECT enabled_models FROM api_providers WHERE id=?",
                    [id],
                    |r| r.get(0),
                )
                .map_err(err)?;
            serde_json::from_str(&stored).map_err(err)?
        } else {
            Vec::new()
        };
        if let Some((model, vision, no_temp)) = edited_model {
            let model = model.trim();
            if !model.is_empty() {
                let next = json!({"id": model, "vision": vision, "disable_temp": no_temp});
                if let Some(current) = models.iter_mut().find(|v| model_id(v) == Some(model)) {
                    if current.is_object() {
                        current["vision"] = vision.into();
                        current["disable_temp"] = no_temp.into();
                    } else {
                        *current = next;
                    }
                } else {
                    models.push(next);
                }
            }
        }
        // Ensure any model assigned to this provider is also recorded in enabled_models.
        for assign in &assignments {
            if let Some((pid_opt, mid)) = assign {
                let mid = mid.trim();
                if !mid.is_empty()
                    && (pid_opt.is_none() || *pid_opt == input.id)
                    && !models.iter().any(|v| model_id(v) == Some(mid))
                {
                    let (vis, nt) = options(&models, mid);
                    models.push(json!({"id": mid, "vision": vis, "disable_temp": nt}));
                }
            }
        }
        input.enabled_models = json!(models).to_string();
        let provider = Self::store_provider(&tx, input)?;
        for ((_, key), assign) in ROUTES.into_iter().zip(assignments) {
            if let Some((pid_opt, mid)) = assign {
                let mid = mid.trim();
                if !mid.is_empty() {
                    let pid = pid_opt.unwrap_or(provider.id);
                    let route = json!({"provider_id": pid, "model_id": mid});
                    tx.execute(
                        "INSERT OR REPLACE INTO app_settings(key,value) VALUES(?,?)",
                        params![key, route.to_string()],
                    )
                    .map_err(err)?;
                    continue;
                }
            }
            tx.execute("DELETE FROM app_settings WHERE key=?1", params![key])
                .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(provider)
    }

    /// Update provider connection metadata without requiring a model edit.
    pub fn save_provider_meta(
        &self,
        mut input: UpsertProviderInput,
    ) -> Result<ApiProvider, String> {
        let mut writer = self.conn.lock().map_err(err)?;
        let tx = writer.transaction().map_err(err)?;
        if let Some(id) = input.id {
            let stored: String = tx
                .query_row(
                    "SELECT enabled_models FROM api_providers WHERE id=?",
                    [id],
                    |r| r.get(0),
                )
                .map_err(err)?;
            input.enabled_models = stored;
        } else if input.enabled_models.trim().is_empty() {
            input.enabled_models = "[]".into();
        }
        let provider = Self::store_provider(&tx, input)?;
        tx.commit().map_err(err)?;
        Ok(provider)
    }

    /// Remove a single model from a provider's enabled list and clear only routes pointing to it.
    pub fn remove_model(&self, provider_id: i64, model: &str) -> Result<ApiProvider, String> {
        let mut writer = self.conn.lock().map_err(err)?;
        let tx = writer.transaction().map_err(err)?;
        let stored: String = tx
            .query_row(
                "SELECT enabled_models FROM api_providers WHERE id=?",
                [provider_id],
                |r| r.get(0),
            )
            .map_err(err)?;
        let mut models: Vec<Value> = serde_json::from_str(&stored).unwrap_or_default();
        models.retain(|v| model_id(v) != Some(model));
        tx.execute(
            "UPDATE api_providers SET enabled_models=?1 WHERE id=?2",
            params![json!(models).to_string(), provider_id],
        )
        .map_err(err)?;
        for (_, key) in ROUTES {
            tx.execute(
                "DELETE FROM app_settings WHERE key=?1 AND CASE WHEN json_valid(value) THEN json_extract(value,'$.provider_id')=?2 AND json_extract(value,'$.model_id')=?3 ELSE 0 END",
                params![key, provider_id, model],
            )
            .map_err(err)?;
        }
        let provider = Self::provider_by_id(&tx, provider_id)?
            .ok_or_else(|| "provider disappeared after remove_model".to_string())?;
        tx.commit().map_err(err)?;
        Ok(provider)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_provider_constraint_upgrades_without_losing_routes_or_reusing_ids() -> Result<(), String>
    {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("legacy.db");
        drop(Database::open(&file)?);
        let old = Connection::open(&file).map_err(err)?;
        old.execute_batch("DROP TABLE api_providers;
            CREATE TABLE api_providers (
              id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL,
              format TEXT CHECK(format IN ('openai','gemini','anthropic')) NOT NULL,
              base_url TEXT NOT NULL, api_key TEXT NOT NULL, enabled_models TEXT NOT NULL,
              created_at DATETIME DEFAULT CURRENT_TIMESTAMP);
            INSERT INTO api_providers VALUES (7,'Old','gemini','https://example.org','fixture','[\"legacy\"]','2024-01-01');
            UPDATE sqlite_sequence SET seq=13 WHERE name='api_providers';
            INSERT OR REPLACE INTO app_settings VALUES ('route_ai_chat','{\"provider_id\":7,\"model_id\":\"legacy\"}');").map_err(err)?;
        drop(old);
        let db = Database::open(&file)?;
        let old = db.get_provider(7)?.unwrap();
        assert_eq!(old.created_at, "2024-01-01");
        assert_eq!(old.format, "gemini");
        assert_eq!(old.enabled_models, r#"["legacy"]"#);
        assert_eq!(old.api_key, "fixture");
        let draft = UpsertProviderInput {
            id: None,
            name: "Custom".into(),
            format: "responses".into(),
            base_url: "https://example.org/v1".into(),
            api_key: "fixture".into(),
            enabled_models:
                r#"[{"id":"model-a","vision":true},{"id":"model-b","disable_temp":true}]"#.into(),
        };
        let p = db.save_provider_and_routes(
            draft,
            None,
            [
                Some((None, "model-a".into())),
                None,
                None,
                Some((Some(7), "legacy".into())),
            ],
        )?;
        assert!(p.id > 13);
        drop(db);
        let db = Database::open(&file)?;
        let saved = db.get_provider(p.id)?.unwrap();
        assert_eq!(saved.format, "responses");
        let models: Vec<Value> = serde_json::from_str(&saved.enabled_models).map_err(err)?;
        assert!(options(&models, "model-a").0 && options(&models, "model-b").1);
        let settings = db.get_all_settings()?;
        assert!(routes(&settings, Some(7), "legacy")[3]);
        assert!(routes(&settings, Some(p.id), "model-a")[0]);
        Ok(())
    }

    #[test]
    fn edits_keep_other_models_and_routes() -> Result<(), String> {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("test.db");
        let db = Database::open(&path)?;
        let mut input = UpsertProviderInput {
            id: None,
            name: "test".into(),
            format: "openai".into(),
            base_url: "local".into(),
            api_key: String::new(),
            enabled_models: r#"["vendor/o3-mini",{"id":"plain","vision":true,"custom":1}]"#.into(),
        };
        let provider = db.upsert_provider(input.clone())?;
        input.id = Some(provider.id);
        let models: Vec<Value> = serde_json::from_str(&provider.enabled_models).unwrap();
        assert_eq!(options(&models, "vendor/o3-mini"), (true, true));
        db.save_model(
            input.clone(),
            "vendor/o3-mini",
            false,
            false,
            [true, false, false, true],
        )?;
        db.save_model(
            input.clone(),
            "plain",
            true,
            false,
            [false, false, true, false],
        )?;
        let saved = db.save_model(
            input.clone(),
            "vendor/o3-mini",
            false,
            true,
            [true, false, false, false],
        )?;
        let settings = db.get_all_settings()?;
        assert_eq!(
            routes(&settings, input.id, "plain"),
            [false, false, true, false]
        );
        assert_eq!(
            routes(&settings, input.id, "vendor/o3-mini"),
            [true, false, false, false]
        );
        assert!(!settings.contains_key("route_ai_chat"));
        let models: Vec<Value> = serde_json::from_str(&saved.enabled_models).unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[1]["custom"], 1);
        assert_eq!(options(&models, "vendor/o3-mini"), (false, true));

        // Update provider metadata without losing models or routes, then reopen DB to verify restart persistence.
        let mut renamed = input.clone();
        renamed.name = "test-renamed".into();
        renamed.api_key = "sk-secret".into();
        db.save_provider_meta(renamed)?;
        let after_remove = db.remove_model(provider.id, "plain")?;
        let remaining: Vec<Value> = serde_json::from_str(&after_remove.enabled_models).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(model_id(&remaining[0]), Some("vendor/o3-mini"));
        drop(db);

        let reopened = Database::open(&path)?;
        let loaded = reopened
            .get_provider(provider.id)?
            .expect("persisted provider");
        assert_eq!(loaded.name, "test-renamed");
        assert_eq!(loaded.api_key, "sk-secret");
        let loaded_models: Vec<Value> = serde_json::from_str(&loaded.enabled_models).unwrap();
        assert_eq!(options(&loaded_models, "vendor/o3-mini"), (false, true));
        let loaded_settings = reopened.get_all_settings()?;
        assert_eq!(
            routes(&loaded_settings, Some(provider.id), "vendor/o3-mini"),
            [true, false, false, false]
        );
        assert!(!loaded_settings.contains_key("route_vision_ocr"));

        reopened.delete_provider(provider.id)?;
        assert!(!reopened
            .get_all_settings()?
            .contains_key("route_full_trans"));
        Ok(())
    }

    #[test]
    fn save_provider_and_routes_supports_unified_default_and_per_scene_models() -> Result<(), String>
    {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&tmp.path().join("routes.db"))?;
        let p1 = db.save_provider_and_routes(
            UpsertProviderInput {
                id: None,
                name: "Primary".into(),
                format: "openai".into(),
                base_url: "https://api.example.com/v1".into(),
                api_key: "sk-1".into(),
                enabled_models: String::new(),
            },
            Some(("gpt-4o-mini", true, false)),
            [
                Some((None, "gpt-4o-mini".into())),
                Some((None, "gpt-4o-mini".into())),
                Some((None, "gpt-4o-mini".into())),
                Some((None, "gpt-4o-mini".into())),
            ],
        )?;
        let settings = db.get_all_settings()?;
        assert_eq!(routes(&settings, Some(p1.id), "gpt-4o-mini"), [true; 4]);

        // Add second provider and mix routes across both providers + clear one route.
        let p2 = db.save_provider_and_routes(
            UpsertProviderInput {
                id: None,
                name: "VisionOnly".into(),
                format: "gemini".into(),
                base_url: "https://generativelanguage.googleapis.com".into(),
                api_key: "sk-2".into(),
                enabled_models: String::new(),
            },
            Some(("gemini-2.5-flash", true, false)),
            [
                Some((Some(p1.id), "gpt-4o-mini".into())),
                None,
                Some((None, "gemini-2.5-flash".into())),
                Some((None, "gemini-2.5-pro".into())),
            ],
        )?;
        let p2_models: Vec<Value> = serde_json::from_str(&p2.enabled_models).unwrap();
        assert!(p2_models
            .iter()
            .any(|v| model_id(v) == Some("gemini-2.5-flash")));
        assert!(p2_models
            .iter()
            .any(|v| model_id(v) == Some("gemini-2.5-pro")));
        let settings = db.get_all_settings()?;
        assert_eq!(
            routes(&settings, Some(p1.id), "gpt-4o-mini"),
            [true, false, false, false]
        );
        assert!(!settings.contains_key("route_selection_trans"));
        assert_eq!(
            routes(&settings, Some(p2.id), "gemini-2.5-flash"),
            [false, false, true, false]
        );
        assert_eq!(
            routes(&settings, Some(p2.id), "gemini-2.5-pro"),
            [false, false, false, true]
        );
        Ok(())
    }
}
