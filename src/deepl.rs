use crate::account::{Client, SERVER};
use anyhow::{Context, Result, bail, ensure};
use rmcp::{
    RoleClient, ServiceExt,
    model::{CallToolRequestParams, CallToolResult, ClientConfig, ProtocolVersion, Tool},
    service::RunningService,
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

/// Supported DeepL target language entry.
pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
}

/// Target languages offered by the desktop interface.
pub const TARGET_LANGUAGES: &[Language] = &[
    Language {
        code: "TR",
        name: "Turkish",
    },
    Language {
        code: "EN-US",
        name: "English (US)",
    },
    Language {
        code: "EN-GB",
        name: "English (UK)",
    },
    Language {
        code: "DE",
        name: "German",
    },
    Language {
        code: "FR",
        name: "French",
    },
    Language {
        code: "ES",
        name: "Spanish",
    },
    Language {
        code: "IT",
        name: "Italian",
    },
    Language {
        code: "PT-BR",
        name: "Portuguese (Brazil)",
    },
    Language {
        code: "PT-PT",
        name: "Portuguese (Portugal)",
    },
    Language {
        code: "RU",
        name: "Russian",
    },
    Language {
        code: "JA",
        name: "Japanese",
    },
    Language {
        code: "KO",
        name: "Korean",
    },
    Language {
        code: "ZH-HANS",
        name: "Chinese (Simplified)",
    },
    Language {
        code: "ZH-HANT",
        name: "Chinese (Traditional)",
    },
    Language {
        code: "AR",
        name: "Arabic",
    },
    Language {
        code: "NL",
        name: "Dutch",
    },
    Language {
        code: "PL",
        name: "Polish",
    },
    Language {
        code: "SV",
        name: "Swedish",
    },
    Language {
        code: "UK",
        name: "Ukrainian",
    },
    Language {
        code: "EL",
        name: "Greek",
    },
    Language {
        code: "BG",
        name: "Bulgarian",
    },
    Language {
        code: "CS",
        name: "Czech",
    },
    Language {
        code: "DA",
        name: "Danish",
    },
    Language {
        code: "ET",
        name: "Estonian",
    },
    Language {
        code: "FI",
        name: "Finnish",
    },
    Language {
        code: "HU",
        name: "Hungarian",
    },
    Language {
        code: "ID",
        name: "Indonesian",
    },
    Language {
        code: "LT",
        name: "Lithuanian",
    },
    Language {
        code: "LV",
        name: "Latvian",
    },
    Language {
        code: "NB",
        name: "Norwegian Bokmål",
    },
    Language {
        code: "RO",
        name: "Romanian",
    },
    Language {
        code: "SK",
        name: "Slovak",
    },
    Language {
        code: "SL",
        name: "Slovenian",
    },
    Language {
        code: "VI",
        name: "Vietnamese",
    },
];

pub struct TranslationResult {
    pub text: String,
    pub detected_source_lang: Option<String>,
}

struct Connection {
    service: RunningService<RoleClient, ClientConfig>,
    tool: Tool,
}

pub struct Translator {
    client: Client,
    connection: Mutex<Option<Connection>>,
}

impl Translator {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            connection: Mutex::new(None),
        }
    }

    async fn connect(&self) -> Result<Connection> {
        let transport = StreamableHttpClientTransport::with_client(
            self.client.clone(),
            StreamableHttpClientTransportConfig::with_uri(SERVER),
        );
        // DeepL accepts 2025-11-25 for the initialize handshake.
        let client = ClientConfig::default().with_protocol_version(ProtocolVersion::V_2025_11_25);
        let service = client
            .serve(transport)
            .await
            .context("Could not connect to DeepL")?;
        let tool = service
            .list_all_tools()
            .await?
            .into_iter()
            .find(|t| t.name == "translate-text")
            .context("Text translation is unavailable for this DeepL account.")?;
        Ok(Connection { service, tool })
    }

    pub async fn translate(&self, source: &str, target: &str) -> Result<TranslationResult> {
        let mut slot = self.connection.lock().await;
        if slot.as_ref().is_none_or(|c| c.service.is_closed()) {
            *slot = Some(self.connect().await?);
        }
        let connection = slot.as_ref().unwrap();
        let args = translation_arguments(&connection.tool, source, target)?;
        let call = CallToolRequestParams::new("translate-text").with_arguments(args);
        match connection.service.call_tool(call).await {
            Ok(reply) => translation_result(reply, target),
            Err(err) => {
                // A later explicit request can reconnect. Never replay a metered translation.
                *slot = None;
                Err(err.into())
            }
        }
    }
}

// The hosted tool advertises its input schema when connecting, including scalar/array
// cardinality and, on some versions, the accepted casing of language codes.
fn translation_arguments(tool: &Tool, source: &str, target: &str) -> Result<Map<String, Value>> {
    let props = tool
        .input_schema
        .get("properties")
        .and_then(Value::as_object)
        .context("DeepL did not provide translation parameters.")?;
    let mut args = Map::new();
    for (key, schema) in props {
        let name = key.replace(['_', '-'], "").to_ascii_lowercase();
        let is_target = matches!(
            name.as_str(),
            "targetlang"
                | "targetlangs"
                | "targetlanguage"
                | "targetlanguages"
                | "targetlanguagecode"
                | "targetlanguagecodes"
        );
        if !is_target
            && !matches!(
                name.as_str(),
                "text" | "texts" | "sourcetext" | "sourcetexts"
            )
        {
            continue;
        }
        let schema = schema
            .get("anyOf")
            .or_else(|| schema.get("oneOf"))
            .and_then(Value::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .find(|s| matches!(s["type"].as_str(), Some("array" | "string")))
            })
            .unwrap_or(schema);
        let item = schema.get("items").unwrap_or(schema);
        let value = if is_target {
            item["enum"]
                .as_array()
                .and_then(|choices| {
                    choices
                        .iter()
                        .filter_map(Value::as_str)
                        .find(|choice| choice.eq_ignore_ascii_case(target))
                })
                .unwrap_or(target)
        } else {
            source
        };
        args.insert(
            key.clone(),
            if schema["type"] == "array" {
                json!([value])
            } else {
                json!(value)
            },
        );
    }
    ensure!(
        args.len() == 2,
        "DeepL returned an unsupported translation format."
    );
    Ok(args)
}

fn translation_result(reply: CallToolResult, target: &str) -> Result<TranslationResult> {
    let content = reply
        .content
        .iter()
        .filter_map(|block| block.as_text().map(|v| v.text.as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    if reply.is_error == Some(true) {
        bail!("DeepL could not translate this text. {content}");
    }
    let from_text = serde_json::from_str::<Value>(&content).ok();
    if let Some(result) = reply
        .structured_content
        .as_ref()
        .and_then(|v| extract_translation(v, target))
        .or_else(|| {
            from_text
                .as_ref()
                .and_then(|v| extract_translation(v, target))
        })
    {
        return Ok(result);
    }
    ensure!(
        !content.trim().is_empty(),
        "DeepL returned an empty translation."
    );
    Ok(TranslationResult {
        text: content,
        detected_source_lang: None,
    })
}

fn extract_translation(data: &Value, target: &str) -> Option<TranslationResult> {
    if let Some(text) = data.as_str() {
        return Some(TranslationResult {
            text: text.into(),
            detected_source_lang: None,
        });
    }
    if let Some(items) = data.as_array() {
        return items
            .first()
            .and_then(|item| extract_translation(item, target));
    }
    let obj = data.as_object()?;
    let nested = [
        "translations",
        "translatedTexts",
        "results",
        "translation",
        "translatedText",
        "translated_text",
        "text",
    ]
    .iter()
    .find_map(|key| obj.get(*key))
    .or_else(|| {
        obj.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(target))
            .map(|(_, value)| value)
    })?;
    let mut result = extract_translation(nested, target)?;
    if result.detected_source_lang.is_none() {
        result.detected_source_lang = [
            "detectedSourceLanguage",
            "detectedSourceLang",
            "detected_source_language",
        ]
        .iter()
        .find_map(|key| obj.get(*key)?.as_str())
        .map(str::to_owned);
    }
    Some(result)
}
