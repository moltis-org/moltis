mod schema_normalization;

use super::{
    normalize_tool_call_arguments_from_schemas, parse_openai_compat_usage,
    parse_responses_completion, parse_tool_calls, sanitize_schema_for_openai_compat,
    strict_mode::patch_schema_for_strict_mode, to_openai_tools, to_responses_api_tools,
};

#[test]
fn openai_usage_removes_cached_tokens_from_flat_input_bucket() {
    let usage = parse_openai_compat_usage(&serde_json::json!({
        "prompt_tokens": 1_000,
        "completion_tokens": 50,
        "prompt_tokens_details": {"cached_tokens": 800}
    }));

    assert_eq!(usage.input_tokens, 200);
    assert_eq!(usage.cache_read_tokens, 800);
    assert_eq!(usage.output_tokens, 50);
}

#[test]
fn responses_usage_removes_cached_tokens_from_flat_input_bucket() {
    let usage = parse_openai_compat_usage(&serde_json::json!({
        "input_tokens": 1_000,
        "output_tokens": 50,
        "input_tokens_details": {"cached_tokens": 800}
    }));

    assert_eq!(usage.input_tokens, 200);
    assert_eq!(usage.cache_read_tokens, 800);
}

#[test]
fn anthropic_compatible_usage_keeps_exclusive_input_bucket() {
    let usage = parse_openai_compat_usage(&serde_json::json!({
        "input_tokens": 200,
        "output_tokens": 50,
        "cache_read_input_tokens": 800,
        "cache_creation_input_tokens": 20
    }));

    assert_eq!(usage.input_tokens, 200);
    assert_eq!(usage.cache_read_tokens, 800);
    assert_eq!(usage.cache_write_tokens, 20);
}

/// Recursively assert that every `required` entry has a corresponding key in
/// `properties`. Panics with `path` context on the first orphaned entry.
fn assert_no_orphaned_required(schema: &serde_json::Value, path: &str) {
    let Some(obj) = schema.as_object() else {
        return;
    };

    // Only check entries that are verifiably absent from the properties map.
    // `required` without `properties` is valid JSON Schema (e.g. with
    // `additionalProperties` or `patternProperties`), so skip the check
    // when no `properties` map exists.
    if let (Some(required), Some(props)) = (
        obj.get("required").and_then(|v| v.as_array()),
        obj.get("properties").and_then(|v| v.as_object()),
    ) {
        for entry in required {
            if let Some(name) = entry.as_str() {
                assert!(
                    props.contains_key(name),
                    "orphaned required entry \"{name}\" at {path} — not in properties {:?}",
                    props.keys().collect::<Vec<_>>()
                );
            }
        }
    }

    // Recurse into properties
    if let Some(props) = obj.get("properties").and_then(|v| v.as_object()) {
        for (key, value) in props {
            assert_no_orphaned_required(value, &format!("{path}.properties.{key}"));
        }
    }
    // Recurse into items
    if let Some(items) = obj.get("items") {
        if items.is_object() {
            assert_no_orphaned_required(items, &format!("{path}.items"));
        } else if let Some(arr) = items.as_array() {
            for (i, item) in arr.iter().enumerate() {
                assert_no_orphaned_required(item, &format!("{path}.items[{i}]"));
            }
        }
    }
    // Recurse into anyOf/oneOf/allOf
    for keyword in ["anyOf", "oneOf", "allOf"] {
        if let Some(variants) = obj.get(keyword).and_then(|v| v.as_array()) {
            for (i, variant) in variants.iter().enumerate() {
                assert_no_orphaned_required(variant, &format!("{path}.{keyword}[{i}]"));
            }
        }
    }
    // Recurse into additionalProperties
    if let Some(ap) = obj.get("additionalProperties")
        && ap.is_object()
    {
        assert_no_orphaned_required(ap, &format!("{path}.additionalProperties"));
    }
}

#[test]
fn parse_tool_calls_preserves_native_falsy_types() {
    let msg = serde_json::json!({
        "tool_calls": [{
            "id": "call_1",
            "function": {
                "name": "grep",
                "arguments": {
                    "offset": 0,
                    "multiline": false,
                    "type": null
                }
            }
        }]
    });

    let calls = parse_tool_calls(&msg);

    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].arguments["offset"], 0);
    assert_eq!(calls[0].arguments["multiline"], false);
    assert!(calls[0].arguments["type"].is_null());
}

#[test]
fn parse_tool_calls_preserve_issue_693_examples() {
    let msg = serde_json::json!({
        "tool_calls": [
            {
                "id": "call_exec",
                "function": {
                    "name": "exec",
                    "arguments": {
                        "command": "echo hello",
                        "timeout": 0
                    }
                }
            },
            {
                "id": "call_edit",
                "function": {
                    "name": "Edit",
                    "arguments": {
                        "replace_all": false
                    }
                }
            },
            {
                "id": "call_grep",
                "function": {
                    "name": "Grep",
                    "arguments": {
                        "offset": 0,
                        "multiline": false,
                        "type": null
                    }
                }
            }
        ]
    });

    let calls = parse_tool_calls(&msg);

    assert_eq!(calls.len(), 3);
    assert_eq!(calls[0].arguments["timeout"], 0);
    assert_eq!(calls[1].arguments["replace_all"], false);
    assert_eq!(calls[2].arguments["offset"], 0);
    assert_eq!(calls[2].arguments["multiline"], false);
    assert!(calls[2].arguments["type"].is_null());
}

#[test]
fn normalize_nullable_enum_none_sentinel_to_null() {
    let tools = vec![serde_json::json!({
        "name": "mcp_tavily_search",
        "description": "Search",
        "parameters": {
            "type": "object",
            "properties": {
                "query": { "type": "string" },
                "time_range": {
                    "type": "string",
                    "enum": ["day", "week", "month", "year"]
                },
                "country": {
                    "type": "string",
                    "enum": ["US", "UK", "FR", "DE"]
                }
            },
            "required": ["query"]
        }
    })];
    let mut tool_calls = vec![moltis_agents::model::ToolCall {
        id: "call_1".to_string(),
        name: "mcp_tavily_search".to_string(),
        arguments: serde_json::json!({
            "query": "rust async",
            "time_range": "None",
            "country": "None"
        }),
        argument_diagnostic: None,
        metadata: None,
    }];

    normalize_tool_call_arguments_from_schemas(&mut tool_calls, &tools);

    assert_eq!(tool_calls[0].arguments["query"], "rust async");
    assert!(tool_calls[0].arguments["time_range"].is_null());
    assert!(tool_calls[0].arguments["country"].is_null());
}

#[test]
fn normalize_preserves_literal_none_enum_value() {
    let tools = vec![serde_json::json!({
        "name": "set_mode",
        "parameters": {
            "type": "object",
            "properties": {
                "mode": { "type": "string", "enum": ["None", "fast"] }
            }
        }
    })];
    let mut tool_calls = vec![moltis_agents::model::ToolCall {
        id: "call_1".to_string(),
        name: "set_mode".to_string(),
        arguments: serde_json::json!({ "mode": "None" }),
        argument_diagnostic: None,
        metadata: None,
    }];

    normalize_tool_call_arguments_from_schemas(&mut tool_calls, &tools);

    assert_eq!(tool_calls[0].arguments["mode"], "None");
}

#[test]
fn normalize_null_only_empty_string_to_null() {
    let tools = vec![serde_json::json!({
        "name": "serialization_probe",
        "parameters": {
            "type": "object",
            "properties": {
                "kind": { "type": "null" },
                "label": { "type": "string" }
            },
            "required": ["kind", "label"]
        }
    })];
    let mut tool_calls = vec![moltis_agents::model::ToolCall {
        id: "call_1".to_string(),
        name: "serialization_probe".to_string(),
        arguments: serde_json::json!({ "kind": "", "label": "" }),
        argument_diagnostic: None,
        metadata: None,
    }];

    normalize_tool_call_arguments_from_schemas(&mut tool_calls, &tools);

    assert!(tool_calls[0].arguments["kind"].is_null());
    assert_eq!(tool_calls[0].arguments["label"], "");
}

#[test]
fn normalize_array_schema_decodes_json_string_array() {
    let tools = vec![serde_json::json!({
        "name": "spawn_agent",
        "parameters": {
            "type": "object",
            "properties": {
                "task": { "type": "string" },
                "allow_tools": {
                    "type": "array",
                    "items": { "type": "string" }
                }
            },
            "required": ["task"]
        }
    })];
    let mut tool_calls = vec![moltis_agents::model::ToolCall {
        id: "call_1".to_string(),
        name: "spawn_agent".to_string(),
        arguments: serde_json::json!({
            "task": "list files",
            "allow_tools": "[\"list_directory\",\"read_file\"]"
        }),
        argument_diagnostic: None,
        metadata: None,
    }];

    normalize_tool_call_arguments_from_schemas(&mut tool_calls, &tools);

    assert_eq!(
        tool_calls[0].arguments["allow_tools"],
        serde_json::json!(["list_directory", "read_file"])
    );
}

#[test]
fn parse_responses_completion_preserves_native_falsy_types() {
    let resp = serde_json::json!({
        "output": [{
            "type": "function_call",
            "call_id": "call_abc",
            "name": "grep",
            "arguments": {
                "offset": 0,
                "multiline": false,
                "type": null
            }
        }],
        "usage": {"input_tokens": 20, "output_tokens": 10}
    });

    let result = parse_responses_completion(&resp);

    assert_eq!(result.tool_calls.len(), 1);
    assert_eq!(result.tool_calls[0].arguments["offset"], 0);
    assert_eq!(result.tool_calls[0].arguments["multiline"], false);
    assert!(result.tool_calls[0].arguments["type"].is_null());
}

#[test]
fn responses_tools_strip_nested_not_schemas() {
    let tools = vec![serde_json::json!({
        "name": "mcp__attio__list-attribute-definitions",
        "description": "Attio test tool",
        "parameters": {
            "type": "object",
            "properties": {
                "query": {
                    "anyOf": [
                        {
                            "anyOf": [
                                {
                                    "not": {
                                        "const": ""
                                    }
                                },
                                {
                                    "type": "string"
                                }
                            ]
                        },
                        {
                            "type": "null"
                        }
                    ]
                }
            }
        }
    })];

    let converted = to_responses_api_tools(&tools);
    let params = &converted[0]["parameters"];
    let encoded = params.to_string();

    assert_eq!(converted[0]["strict"], true);
    assert!(!encoded.contains("\"not\""));
    assert_eq!(params["type"], "object");
    assert_eq!(params["additionalProperties"], false);
    assert_eq!(params["required"], serde_json::json!(["query"]));
}

#[test]
fn sanitize_schema_for_openai_compat_strips_recursive_unsupported_keywords() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "config": {
                "type": "object",
                "properties": {
                    "mode": { "type": "string" }
                },
                "if": {
                    "required": ["mode"]
                },
                "then": {
                    "properties": {
                        "enabled": { "type": "boolean" }
                    }
                },
                "else": {
                    "properties": {
                        "enabled": { "type": "boolean" }
                    }
                },
                "dependentSchemas": {
                    "mode": {
                        "properties": {
                            "extra": { "type": "string" }
                        }
                    }
                },
                "patternProperties": {
                    "^x-": { "type": "string" }
                },
                "dependentRequired": {
                    "mode": ["enabled"]
                },
                "unevaluatedProperties": false,
                "unevaluatedItems": false,
                "propertyNames": {
                    "minLength": 1
                },
                "contains": {
                    "type": "string"
                },
                "minContains": 1,
                "maxContains": 2,
                "minProperties": 1,
                "maxProperties": 4,
                "const": "active",
                "x-custom": "remove-me",
                "items": {
                    "not": {
                        "type": "integer"
                    }
                }
            }
        }
    });

    sanitize_schema_for_openai_compat(&mut schema);
    let encoded = schema.to_string();

    for keyword in [
        "\"if\"",
        "\"then\"",
        "\"else\"",
        "\"dependentSchemas\"",
        "\"patternProperties\"",
        "\"dependentRequired\"",
        "\"unevaluatedProperties\"",
        "\"unevaluatedItems\"",
        "\"propertyNames\"",
        "\"contains\"",
        "\"minContains\"",
        "\"maxContains\"",
        "\"minProperties\"",
        "\"maxProperties\"",
        "\"not\"",
        "\"x-custom\"",
    ] {
        assert!(!encoded.contains(keyword), "{keyword} should be removed");
    }
    assert_eq!(
        schema["properties"]["config"]["enum"],
        serde_json::json!(["active"])
    );
    assert_eq!(
        schema["properties"]["config"]["properties"]["mode"]["type"],
        "string"
    );
}

#[test]
fn sanitize_schema_for_openai_compat_recurses_into_array_form_items() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "tuple": {
                "type": "array",
                "items": [
                    {
                        "type": "string",
                        "not": { "const": "" }
                    },
                    {
                        "type": "object",
                        "patternProperties": {
                            "^x-": { "type": "string" }
                        }
                    }
                ]
            }
        }
    });

    sanitize_schema_for_openai_compat(&mut schema);

    let Some(tuple_items) = schema["properties"]["tuple"]["items"].as_array() else {
        panic!("tuple items should remain an array");
    };
    assert!(tuple_items[0].get("not").is_none());
    assert!(tuple_items[1].get("patternProperties").is_none());
}

#[test]
fn to_openai_tools_strict_mode_applied_by_default() {
    let tools = vec![serde_json::json!({
        "name": "create_file",
        "description": "Create a file",
        "parameters": {
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "content": { "type": "string" },
                "overwrite": { "type": "boolean" }
            },
            "required": ["path"]
        }
    })];

    let converted = to_openai_tools(&tools, true);
    assert_eq!(converted.len(), 1);

    let func = &converted[0]["function"];
    assert_eq!(func["strict"], true);
    assert_eq!(func["parameters"]["additionalProperties"], false);

    let Some(required) = func["parameters"]["required"].as_array() else {
        panic!("required should be an array");
    };
    let required_names: Vec<&str> = required.iter().filter_map(|v| v.as_str()).collect();
    assert!(required_names.contains(&"path"));
    assert!(required_names.contains(&"content"));
    assert!(required_names.contains(&"overwrite"));
}

#[test]
fn to_openai_tools_non_strict_skips_patching() {
    let tools = vec![serde_json::json!({
        "name": "create_file",
        "description": "Create a file",
        "parameters": {
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "content": { "type": "string" },
                "overwrite": { "type": "boolean" }
            },
            "required": ["path"]
        }
    })];

    let converted = to_openai_tools(&tools, false);
    assert_eq!(converted.len(), 1);

    let func = &converted[0]["function"];
    assert_eq!(func["strict"], false);

    let serialized = func["parameters"].to_string();
    assert!(
        !serialized.contains("additionalProperties"),
        "strict mode should not inject additionalProperties: {serialized}"
    );
    assert!(
        !serialized.contains("[\"boolean\""),
        "strict mode should not produce array-form types: {serialized}"
    );
    assert!(
        !serialized.contains("[\"string\""),
        "strict mode should not produce array-form types: {serialized}"
    );
}

#[test]
fn to_openai_tools_non_strict_complex_cron_like_schema() {
    let tools = vec![serde_json::json!({
        "name": "schedule_cron",
        "description": "Schedule a cron job",
        "parameters": {
            "type": "object",
            "properties": {
                "name": { "type": "string" },
                "job": {
                    "type": "object",
                    "properties": {
                        "enabled": { "type": "boolean" },
                        "schedule": { "type": "string" },
                        "retry": { "type": "boolean" },
                        "mode": {
                            "type": "string",
                            "enum": ["once", "recurring"]
                        },
                        "config": {
                            "type": "object",
                            "properties": {
                                "timeout": { "type": "integer" },
                                "verbose": { "type": "boolean" }
                            },
                            "required": ["timeout"]
                        }
                    },
                    "required": ["schedule"]
                }
            },
            "required": ["name", "job"]
        }
    })];

    let converted = to_openai_tools(&tools, false);
    let func = &converted[0]["function"];
    assert_eq!(func["strict"], false);

    let serialized = func["parameters"].to_string();
    assert!(
        !serialized.contains("[\"boolean\""),
        "should not contain array-form types: {serialized}"
    );
    assert!(
        !serialized.contains("[\"string\""),
        "should not contain array-form types: {serialized}"
    );
    assert!(
        !serialized.contains("[\"integer\""),
        "should not contain array-form types: {serialized}"
    );

    let Some(job_required) = func["parameters"]["properties"]["job"]["required"].as_array() else {
        panic!("job required should be an array");
    };
    assert_eq!(job_required.len(), 1);
    assert_eq!(job_required[0], "schedule");

    let Some(config_required) =
        func["parameters"]["properties"]["job"]["properties"]["config"]["required"].as_array()
    else {
        panic!("config required should be an array");
    };
    assert_eq!(config_required.len(), 1);
    assert_eq!(config_required[0], "timeout");
}

/// Issue #712: optional enum properties must include `null` in the enum
/// array when strict mode makes them nullable, otherwise the LLM sends
/// the literal string `"null"` instead of JSON null.
#[test]
fn strict_mode_nullable_enum_includes_null_in_enum_values() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "query": { "type": "string" },
            "time_range": {
                "type": "string",
                "enum": ["day", "week", "month", "year"],
                "description": "Time range filter"
            },
            "country": {
                "type": "string",
                "enum": ["US", "UK", "FR", "DE"]
            }
        },
        "required": ["query"]
    });

    patch_schema_for_strict_mode(&mut schema);

    // time_range and country are originally optional, so strict mode makes
    // them nullable. The enum array must include null alongside the original
    // string values.
    let time_range = &schema["properties"]["time_range"];
    let Some(time_enum) = time_range["enum"].as_array() else {
        panic!("time_range should have enum");
    };
    assert!(
        time_enum.iter().any(|v| v.is_null()),
        "time_range enum should include null, got: {time_enum:?}"
    );
    assert_eq!(time_enum.len(), 5, "original 4 values + null");

    let country = &schema["properties"]["country"];
    let Some(country_enum) = country["enum"].as_array() else {
        panic!("country should have enum");
    };
    assert!(
        country_enum.iter().any(|v| v.is_null()),
        "country enum should include null, got: {country_enum:?}"
    );

    // query is originally required — its enum (if any) should NOT get null injected
    assert!(schema["properties"]["query"]["enum"].is_null());
}

/// Issue #712: required enum properties should NOT get null added to
/// their enum values, even though strict mode still processes them.
#[test]
fn strict_mode_required_enum_keeps_original_values() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "mode": {
                "type": "string",
                "enum": ["search", "lookup"]
            }
        },
        "required": ["mode"]
    });

    patch_schema_for_strict_mode(&mut schema);

    let Some(mode_enum) = schema["properties"]["mode"]["enum"].as_array() else {
        panic!("mode should have enum");
    };
    assert_eq!(
        mode_enum.len(),
        2,
        "required enum should keep original values only"
    );
    assert!(
        !mode_enum.iter().any(|v| v.is_null()),
        "required enum should not include null"
    );
}

/// Issue #712: end-to-end test through `to_openai_tools` with an MCP-style
/// schema that has optional enum parameters.
#[test]
fn to_openai_tools_strict_nullable_enum_has_null() {
    let tools = vec![serde_json::json!({
        "name": "mcp__tavily__search",
        "description": "Search the web",
        "parameters": {
            "type": "object",
            "properties": {
                "query": { "type": "string" },
                "time_range": {
                    "type": "string",
                    "enum": ["day", "week", "month", "year"]
                }
            },
            "required": ["query"]
        }
    })];

    let converted = to_openai_tools(&tools, true);
    let params = &converted[0]["function"]["parameters"];

    let Some(time_enum) = params["properties"]["time_range"]["enum"].as_array() else {
        panic!("time_range should have enum");
    };
    assert!(
        time_enum.iter().any(|v| v.is_null()),
        "time_range enum should include null after strict-mode patching, got: {time_enum:?}"
    );
}

/// Fireworks regression: canonicalization strips `"type": "string"` from
/// enum properties when all enum values are strings. The post-canonicalization
/// `RestoreEnumTypeTransform` must re-infer and restore the type annotation
/// so providers like Fireworks AI don't reject the schema with 400.
#[test]
fn sanitize_restores_type_on_string_enum() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["navigate", "click", "scroll"]
            }
        },
        "required": ["action"]
    });

    sanitize_schema_for_openai_compat(&mut schema);

    assert_eq!(
        schema["properties"]["action"]["type"], "string",
        "type must be restored after canonicalization strips it"
    );
    let Some(enum_values) = schema["properties"]["action"]["enum"].as_array() else {
        panic!("enum should be preserved");
    };
    assert_eq!(enum_values.len(), 3);
}

/// Fireworks regression: `"type": "boolean"` gets canonicalized to
/// `"enum": [false, true]` (lower_boolean_and_null_types). The restore
/// transform must re-add `"type": "boolean"`.
#[test]
fn sanitize_restores_type_on_boolean_enum() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "verbose": { "type": "boolean" }
        }
    });

    sanitize_schema_for_openai_compat(&mut schema);

    assert_eq!(
        schema["properties"]["verbose"]["type"], "boolean",
        "type must be restored for boolean enums"
    );
}

/// Fireworks regression: integer enum values (e.g. priority levels) must
/// also get their type restored after canonicalization.
#[test]
fn sanitize_restores_type_on_integer_enum() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "priority": { "type": "integer", "enum": [1, 2, 3] }
        }
    });

    sanitize_schema_for_openai_compat(&mut schema);

    assert_eq!(
        schema["properties"]["priority"]["type"], "integer",
        "type must be restored for integer enums"
    );
}

/// Mixed integer+float enum values should infer "number" since JSON Schema
/// "number" subsumes "integer".
#[test]
fn sanitize_infers_number_for_mixed_int_float_enum() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "threshold": {
                "enum": [1, 1.5, 2]
            }
        }
    });

    sanitize_schema_for_openai_compat(&mut schema);

    assert_eq!(
        schema["properties"]["threshold"]["type"], "number",
        "mixed integer+float enum should infer number"
    );
}

/// End-to-end: `to_openai_tools` with strict=true must preserve type
/// annotations on enum properties after the full pipeline.
#[test]
fn to_openai_tools_strict_preserves_enum_type_annotation() {
    let tools = vec![serde_json::json!({
        "name": "browser_action",
        "description": "Perform a browser action",
        "parameters": {
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["navigate", "click", "scroll"]
                },
                "enabled": { "type": "boolean" }
            },
            "required": ["action"]
        }
    })];

    let converted = to_openai_tools(&tools, true);
    let params = &converted[0]["function"]["parameters"];

    assert_eq!(
        params["properties"]["action"]["type"], "string",
        "string enum must retain type through strict pipeline"
    );
    // `enabled` is optional → strict mode makes it nullable → type becomes
    // ["boolean", "null"]. The important thing is that "type" is present
    // (not stripped), and includes "boolean".
    let enabled_type = &params["properties"]["enabled"]["type"];
    let has_boolean = if let Some(arr) = enabled_type.as_array() {
        arr.iter().any(|v| v.as_str() == Some("boolean"))
    } else {
        enabled_type.as_str() == Some("boolean")
    };
    assert!(
        has_boolean,
        "boolean must retain type through strict pipeline, got: {enabled_type}"
    );
}

/// Mixed enum values (e.g. string + integer) should NOT get a type
/// inferred, since there's no single type that covers all values.
#[test]
fn sanitize_does_not_infer_type_for_mixed_enums() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "value": {
                "enum": ["auto", 42]
            }
        }
    });

    sanitize_schema_for_openai_compat(&mut schema);

    // Mixed types → no single type can be inferred
    assert!(
        schema["properties"]["value"]["type"].is_null(),
        "mixed enum should not get a type annotation"
    );
}

/// Issue #747: MCP tools (e.g. Home Assistant) may have `required` entries
/// referencing properties not defined in `properties`. Canonicalization adds
/// implicit `{}` schemas for these, but the prune transform removes them from
/// `required` since Gemini rejects properties without usable type info.
#[test]
fn sanitize_prunes_orphaned_required_entries() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "entity_id": { "type": "string" },
            "brightness": { "type": "integer" }
        },
        "required": ["entity_id", "brightness", "color_temp", "transition"]
    });

    sanitize_schema_for_openai_compat(&mut schema);

    let required = schema["required"]
        .as_array()
        .unwrap_or_else(|| panic!("required should be an array"));
    let names: Vec<&str> = required.iter().filter_map(|v| v.as_str()).collect();
    assert!(
        names.contains(&"entity_id"),
        "defined property must stay in required"
    );
    assert!(
        names.contains(&"brightness"),
        "defined property must stay in required"
    );
    assert!(
        !names.contains(&"color_temp"),
        "orphaned property must be pruned from required"
    );
    assert!(
        !names.contains(&"transition"),
        "orphaned property must be pruned from required"
    );
    assert_eq!(names.len(), 2);
}

/// Issue #747: orphaned `required` entries in nested object schemas must
/// also be pruned (e.g. MCP tools with deeply nested parameters).
#[test]
fn sanitize_prunes_orphaned_required_in_nested_objects() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "target": {
                "type": "object",
                "properties": {
                    "entity_id": { "type": "string" }
                },
                "required": ["entity_id", "area_id", "device_id"]
            }
        },
        "required": ["target"]
    });

    sanitize_schema_for_openai_compat(&mut schema);

    let nested_required = schema["properties"]["target"]["required"]
        .as_array()
        .unwrap_or_else(|| panic!("nested required should be an array"));
    let names: Vec<&str> = nested_required.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(
        names,
        vec!["entity_id"],
        "only entity_id should remain — area_id and device_id had no real schema"
    );
}

/// Issue #747: end-to-end through `to_openai_tools` with strict=false
/// (OpenRouter → Gemini path). Orphaned required entries must be pruned
/// so Gemini doesn't reject with "property is not defined".
#[test]
fn to_openai_tools_non_strict_prunes_orphaned_required() {
    let tools = vec![serde_json::json!({
        "name": "mcp__ha__light_turn_on",
        "description": "Turn on a light",
        "parameters": {
            "type": "object",
            "properties": {
                "entity_id": { "type": "string" },
                "brightness": { "type": "integer" }
            },
            "required": ["entity_id", "color_temp", "transition"]
        }
    })];

    let converted = to_openai_tools(&tools, false);
    let params = &converted[0]["function"]["parameters"];

    let required = params["required"]
        .as_array()
        .unwrap_or_else(|| panic!("required should be an array"));
    let names: Vec<&str> = required.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(
        names,
        vec!["entity_id"],
        "only defined properties should remain in required"
    );
}

/// Issue #747: schemas where `required` references properties only defined
/// through `dependentSchemas` — after canonicalization and keyword stripping,
/// those properties lack usable schemas and are pruned from `required`.
/// The `dependentSchemas` keyword itself must also be stripped.
#[test]
fn sanitize_prunes_required_from_stripped_dependent_schemas() {
    let mut schema = serde_json::json!({
        "type": "object",
        "properties": {
            "mode": { "type": "string" }
        },
        "dependentSchemas": {
            "mode": {
                "properties": {
                    "extra_param": { "type": "string" }
                }
            }
        },
        "required": ["mode", "extra_param"]
    });

    sanitize_schema_for_openai_compat(&mut schema);

    let required = schema["required"]
        .as_array()
        .unwrap_or_else(|| panic!("required should be an array"));
    let names: Vec<&str> = required.iter().filter_map(|v| v.as_str()).collect();
    assert!(names.contains(&"mode"), "mode should stay in required");
    assert!(
        !names.contains(&"extra_param"),
        "extra_param should be pruned — only defined via dependentSchemas"
    );
    // `dependentSchemas` itself must be stripped
    assert!(
        schema.get("dependentSchemas").is_none(),
        "dependentSchemas should be stripped"
    );
}

/// Issue #743: MCP tools declaring `$schema: "http://json-schema.org/draft-07/schema#"`
/// (e.g. Attio) bypass canonicalization entirely because `SchemaDocument::from_json()`
/// only accepts Draft 2020-12. Without canonicalization, stripping `not` leaves
/// empty `{}` schemas inside `anyOf` which OpenAI rejects ("schema must have a
/// 'type' key"). The sanitizer must strip `$schema` before canonicalization so
/// that draft-07 schemas get the same AST resolution as draft 2020-12.
#[test]
fn sanitize_draft07_schema_strips_unsupported_keywords() {
    // Reproduces the Attio MCP schema pattern from issue #743:
    // nested anyOf with `not` and no `type` key, declared as draft-07.
    let mut schema = serde_json::json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": {
            "query": {
                "anyOf": [
                    {
                        "anyOf": [
                            {
                                "not": {
                                    "const": ""
                                }
                            },
                            {
                                "type": "string"
                            }
                        ]
                    },
                    {
                        "type": "null"
                    }
                ]
            }
        }
    });

    sanitize_schema_for_openai_compat(&mut schema);
    let encoded = schema.to_string();

    // `$schema` must be stripped.
    assert!(
        !encoded.contains("$schema"),
        "$schema should be removed, got: {encoded}"
    );
    // `not` must be stripped.
    assert!(
        !encoded.contains("\"not\""),
        "\"not\" should be removed from draft-07 schema, got: {encoded}"
    );

    // Critical assertion: no empty `{}` schemas left inside anyOf variants.
    // Without canonicalization, stripping `not` leaves `{}` which OpenAI
    // rejects with "schema must have a 'type' key".
    assert!(
        !encoded.contains("{}"),
        "empty schemas should not remain after sanitization, got: {encoded}"
    );
    // The root `type: object` must survive.
    assert_eq!(schema["type"], "object");
}

#[test]
fn derive_prompt_cache_key_is_stable_bounded_and_hides_raw_session_key() {
    use super::derive_prompt_cache_key;

    assert!(derive_prompt_cache_key("").is_none());
    assert!(derive_prompt_cache_key("   \t\n  ").is_none());

    let Some(k1) = derive_prompt_cache_key("telegram:bot1:dm:+15551234567") else {
        panic!("expected key for non-empty session");
    };
    let Some(k2) = derive_prompt_cache_key("  telegram:bot1:dm:+15551234567  ") else {
        panic!("expected key for trimmed session");
    };
    let Some(other) = derive_prompt_cache_key("telegram:bot1:dm:+15559876543") else {
        panic!("expected key for second session");
    };

    assert_eq!(k1, k2, "prompt_cache_key must be stable across calls");
    assert_ne!(k1, other, "distinct sessions must produce distinct keys");
    assert_eq!(
        k1.len(),
        64,
        "SHA-256 hex digest fits OpenAI's 64-char limit"
    );
    assert!(k1.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(!k1.contains("5551234567"));

    let very_long = "session:".to_string() + &"a".repeat(500);
    let Some(long_key) = derive_prompt_cache_key(&very_long) else {
        panic!("expected key for long session");
    };
    assert_eq!(long_key.len(), 64);
}

#[test]
fn to_responses_api_tools_sorts_deterministically_by_name() {
    let tool_z = serde_json::json!({
        "name": "zeta_tool",
        "description": "Zeta",
        "parameters": { "type": "object", "properties": { "b": { "type": "string" }, "a": { "type": "string" } } }
    });
    let tool_a = serde_json::json!({
        "name": "alpha_tool",
        "description": "Alpha",
        "parameters": { "type": "object", "properties": {} }
    });
    let tool_m = serde_json::json!({
        "name": "middle_tool",
        "description": "Middle",
        "parameters": { "type": "object", "properties": {} }
    });

    let first = to_responses_api_tools(&[tool_z.clone(), tool_a.clone(), tool_m.clone()]);
    let second = to_responses_api_tools(&[tool_m, tool_z, tool_a]);

    let first_json = serde_json::to_string(&first).unwrap_or_default();
    let second_json = serde_json::to_string(&second).unwrap_or_default();
    assert_eq!(
        first_json, second_json,
        "tool serialization must be byte-identical regardless of input order"
    );
    let names: Vec<&str> = first.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, vec!["alpha_tool", "middle_tool", "zeta_tool"]);
}

#[test]
fn split_responses_instructions_for_gpt6_2_uses_leading_developer_message() {
    use {
        super::split_responses_instructions_and_input_for_model, moltis_agents::model::ChatMessage,
    };

    let messages = vec![
        ChatMessage::system("System part 1"),
        ChatMessage::system("System part 2"),
        ChatMessage::user("Hello"),
    ];

    let (instructions, input) =
        split_responses_instructions_and_input_for_model("gpt-6.2-sol", messages.clone());
    assert!(instructions.is_none());
    assert_eq!(input.len(), 2);
    assert_eq!(input[0]["role"], "developer");
    assert_eq!(input[0]["content"][0]["type"], "input_text");
    assert_eq!(
        input[0]["content"][0]["text"],
        "System part 1\n\nSystem part 2"
    );
    assert_eq!(input[1]["role"], "user");

    let (legacy_instructions, legacy_input) =
        split_responses_instructions_and_input_for_model("gpt-5.6-sol", messages);
    assert_eq!(
        legacy_instructions.as_deref(),
        Some("System part 1\n\nSystem part 2")
    );
    assert_eq!(legacy_input.len(), 1);
    assert_eq!(legacy_input[0]["role"], "user");
}
