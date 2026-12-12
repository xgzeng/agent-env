//! JSON Schema parameter extraction and byte-size formatting for MCP inspection.

use std::collections::BTreeSet;

pub(super) struct SchemaParam {
    pub(super) name: String,
    pub(super) ty: String,
    pub(super) required: bool,
    pub(super) description: Option<String>,
}

pub(super) fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}

pub(super) fn extract_schema_params(schema: &serde_json::Value) -> Vec<SchemaParam> {
    let Some(properties) = schema.get("properties").and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    let required_set: BTreeSet<&str> = schema
        .get("required")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .collect();

    let mut params: Vec<SchemaParam> = properties
        .iter()
        .map(|(name, spec)| {
            let ty = spec
                .get("type")
                .map(|t| match t {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Array(arr) => arr
                        .iter()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(" | "),
                    _ => "any".to_owned(),
                })
                .unwrap_or_else(|| {
                    if spec.get("enum").is_some() {
                        "enum".to_owned()
                    } else if spec.get("anyOf").is_some() || spec.get("oneOf").is_some() {
                        "union".to_owned()
                    } else {
                        "any".to_owned()
                    }
                });
            let description = spec
                .get("description")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            SchemaParam {
                name: name.clone(),
                ty,
                required: required_set.contains(name.as_str()),
                description,
            }
        })
        .collect();
    // Show required parameters first, then alphabetical.
    params.sort_by(|a, b| {
        b.required
            .cmp(&a.required)
            .then_with(|| a.name.cmp(&b.name))
    });
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_schema_params_sorts_required_first_and_formats_types() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "zeta": { "type": "integer", "description": "Optional limit" },
                "alpha": { "type": ["string", "null"], "description": "Required query" },
                "mode": { "enum": ["fast", "deep"] },
                "beta": { "type": "boolean" }
            },
            "required": ["beta", "alpha"]
        });

        let params = extract_schema_params(&schema);
        assert_eq!(params.len(), 4);
        assert_eq!(params[0].name, "alpha");
        assert!(params[0].required);
        assert_eq!(params[0].ty, "string | null");
        assert_eq!(params[0].description.as_deref(), Some("Required query"));

        assert_eq!(params[1].name, "beta");
        assert!(params[1].required);
        assert_eq!(params[1].ty, "boolean");

        assert_eq!(params[2].name, "mode");
        assert!(!params[2].required);
        assert_eq!(params[2].ty, "enum");

        assert_eq!(params[3].name, "zeta");
        assert!(!params[3].required);
        assert_eq!(params[3].ty, "integer");
    }

    #[test]
    fn extract_schema_params_handles_empty_schema() {
        let schema = serde_json::json!({ "type": "object" });
        assert!(extract_schema_params(&schema).is_empty());
    }

    #[test]
    fn format_bytes_scales_units() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(2 * 1024 * 1024), "2.0 MiB");
    }
}
