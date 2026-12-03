use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Discovery always uses v1beta — all models are listed here regardless of generation endpoint version
const MODELS_API_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";
const CACHE_TTL: Duration = Duration::from_secs(300); // 5 minutes

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiModel {
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub display_name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub description: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub supported_generation_methods: Vec<String>,
}

/// A field sent as `null` reads as its default, like a missing one.
fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

impl GeminiModel {
    /// Whether to offer the model for chat. An entry that lists its methods
    /// must include `generateContent`; one that lists none (Google has
    /// started returning such entries) is kept when it is a Gemini model.
    fn offered_for_chat(&self) -> bool {
        if self.supported_generation_methods.is_empty() {
            return self.name.trim_start_matches("models/").starts_with("gemini-");
        }
        self.supported_generation_methods
            .iter()
            .any(|m| m == "generateContent")
    }
}

/// Parse one page of the models list, entry by entry: an entry this build
/// can't read (a missing or retyped field) is skipped instead of failing the
/// whole list, and a missing display name falls back to the id.
fn parse_models_page(body: &str) -> Result<(Vec<GeminiModel>, Option<String>), ModelFetchError> {
    let page: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| ModelFetchError::ParseError(format!("the model list wasn't valid JSON ({e})")))?;
    let entries = page.get("models").and_then(|m| m.as_array());
    let mut models = Vec::new();
    let mut skipped = 0usize;
    for entry in entries.into_iter().flatten() {
        match serde_json::from_value::<GeminiModel>(entry.clone()) {
            Ok(mut model) => {
                if model.display_name.trim().is_empty() {
                    model.display_name = model.name.trim_start_matches("models/").to_string();
                }
                models.push(model);
            }
            Err(_) => skipped += 1,
        }
    }
    if skipped > 0 {
        tracing::warn!("Gemini model list: skipped {} unreadable entries", skipped);
    }
    let next = page
        .get("nextPageToken")
        .and_then(|t| t.as_str())
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    Ok((models, next))
}

struct ModelsCache {
    models: Vec<GeminiModel>,
    fetched_at: Instant,
}

lazy_static::lazy_static! {
    static ref MODELS_CACHE: Arc<Mutex<Option<ModelsCache>>> = Arc::new(Mutex::new(None));
}

#[derive(Debug, thiserror::Error)]
pub enum ModelFetchError {
    #[error("HTTP request failed: {0}")]
    RequestFailed(#[from] reqwest::Error),
    #[error("No API key provided")]
    NoApiKey,
    #[error("Invalid API key")]
    #[allow(dead_code)]
    InvalidApiKey,
    #[error("Failed to parse response: {0}")]
    ParseError(String),
}

/// Validate a Gemini API key by making a lightweight API call
/// Returns Ok(()) if valid, Err with message if invalid
pub async fn validate_gemini_api_key(api_key: &str) -> Result<(), String> {
    if api_key.trim().is_empty() {
        return Err("API key cannot be empty".to_string());
    }

    let client = Client::new();
    // Key goes in the x-goog-api-key header, never the URL.
    let url = format!("{}?pageSize=1", MODELS_API_URL);

    match crate::llm::gemini::with_gemini_key(client.get(&url), api_key).send().await {
        Ok(response) => {
            let status = response.status();
            if status.is_success() {
                Ok(())
            } else if status.as_u16() == 400 || status.as_u16() == 401 || status.as_u16() == 403 {
                Err("Invalid API key".to_string())
            } else {
                let error_text = response.text().await.unwrap_or_default();
                Err(format!("API error ({}): {}", status, error_text))
            }
        }
        Err(e) => Err(format!("Network error: {}", crate::log_utils::net_err(e))),
    }
}

/// Fetch available Gemini models from the API
/// Returns cached results if available and not expired
pub async fn fetch_gemini_models(
    api_key: Option<&str>,
) -> Result<Vec<GeminiModel>, ModelFetchError> {
    // Check if we have a valid cached result
    {
        let cache = MODELS_CACHE.lock().ok();
        if let Some(cached) = cache.as_ref().and_then(|c| c.as_ref()) {
            if cached.fetched_at.elapsed() < CACHE_TTL {
                tracing::debug!("Returning cached models list");
                return Ok(cached.models.clone());
            }
        }
    }

    // Require API key for fetching
    let api_key = api_key.ok_or(ModelFetchError::NoApiKey)?;

    tracing::debug!("Fetching Gemini models from API");

    let client = Client::new();
    let mut all_models = Vec::new();
    let mut page_token: Option<String> = None;

    // Fetch all pages of models
    loop {
        let mut url = MODELS_API_URL.to_string();
        if let Some(token) = &page_token {
            url.push_str(&format!("?pageToken={}", token));
        }

        let response = crate::llm::gemini::with_gemini_key(client.get(&url), api_key)
            .send()
            .await
            .map_err(|e| e.without_url())?;

        if !response.status().is_success() {
            let status = response.status();
            let error_text = response.text().await.unwrap_or_default();
            return Err(ModelFetchError::ParseError(format!(
                "API returned status {}: {}",
                status, error_text
            )));
        }

        let body = response.text().await.map_err(|e| e.without_url())?;
        let (models, next_page_token) = parse_models_page(&body)?;
        all_models.extend(models);

        if next_page_token.is_none() {
            break;
        }
        page_token = next_page_token;
    }

    // Filter to only models that support generateContent
    let filtered_models: Vec<GeminiModel> = all_models
        .into_iter()
        .filter(GeminiModel::offered_for_chat)
        .collect();

    tracing::debug!(
        "Fetched {} models supporting generateContent",
        filtered_models.len()
    );

    // Update cache
    if let Ok(mut cache) = MODELS_CACHE.lock() {
        *cache = Some(ModelsCache {
            models: filtered_models.clone(),
            fetched_at: Instant::now(),
        });
    }

    Ok(filtered_models)
}

/// Clear the models cache, forcing a fresh fetch on next request
pub fn clear_models_cache() {
    if let Ok(mut cache) = MODELS_CACHE.lock() {
        *cache = None;
    }
    tracing::debug!("Cleared models cache");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_fetch_models_no_api_key() {
        let result = fetch_gemini_models(None).await;
        assert!(matches!(result, Err(ModelFetchError::NoApiKey)));
    }

    #[test]
    fn a_page_with_odd_entries_still_lists_the_readable_ones() {
        let body = r#"{
            "models": [
                {"name": "models/gemini-3.8-flash", "displayName": "Gemini 3.8 Flash",
                 "supportedGenerationMethods": ["generateContent", "countTokens"]},
                {"name": "models/gemini-4-neon"},
                {"name": "models/gemini-4-argon", "displayName": null},
                {"name": "models/text-embedding-9", "displayName": "Embedding",
                 "supportedGenerationMethods": ["embedContent"]},
                {"name": "models/veo-5"},
                {"displayName": "No id"},
                "not an object"
            ],
            "nextPageToken": "abc"
        }"#;
        let (models, next) = parse_models_page(body).expect("parses");
        assert_eq!(next.as_deref(), Some("abc"));
        let offered: Vec<(&str, &str)> = models
            .iter()
            .filter(|m| m.offered_for_chat())
            .map(|m| (m.name.as_str(), m.display_name.as_str()))
            .collect();
        assert_eq!(
            offered,
            [
                ("models/gemini-3.8-flash", "Gemini 3.8 Flash"),
                ("models/gemini-4-neon", "gemini-4-neon"),
                ("models/gemini-4-argon", "gemini-4-argon"),
            ]
        );
    }

    #[test]
    fn an_empty_or_broken_page_is_handled() {
        let (models, next) = parse_models_page("{}").expect("parses");
        assert!(models.is_empty() && next.is_none());
        assert!(matches!(parse_models_page("<html>"), Err(ModelFetchError::ParseError(_))));
    }

    #[test]
    fn test_clear_cache() {
        // This test just ensures the function doesn't panic
        clear_models_cache();
    }
}
