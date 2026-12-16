use gv_core::settings::Settings;
use gv_session::{Call, DatasetRequest, InspectInterval, QueryRequest, Session};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::HashSet, error::Error, fmt::Write, fs, path::Path};

#[derive(Serialize, Deserialize)]
struct SqlExample {
    request: QueryRequest,
    response: Value,
}

fn example_query() -> QueryRequest {
    QueryRequest {
        region: Some(InspectInterval {
            contig: "chr20".to_owned(),
            start: 2_652_650,
            end: 2_652_750,
        }),
        sql: "SELECT v.start, v.reference, v.alternate, allele_at(c.op, v.start) AS allele, count(*) AS reads, round(avg(qual_at(c.op, v.start)), 1) AS mean_bq, round(avg(r.mapq), 1) AS mean_mapq FROM variants v JOIN cigar_ops c ON c.ref_start <= v.start AND c.ref_end >= v.start JOIN reads r ON c.track_id = r.track_id AND c.read_id = r.read_id WHERE c.kind IN ('M', '=', 'X', 'D') AND NOT r.duplicate AND NOT r.secondary AND NOT r.supplementary GROUP BY 1, 2, 3, 4 ORDER BY v.start, reads DESC".to_owned(),
        limit: Some(20),
    }
}

pub fn render_tools() -> Result<String, Box<dyn Error>> {
    let tools = gv_mcp::tools();
    let mut table = String::from("| Tool | Parameters | Description |\n|---|---|---|\n");
    for tool in tools {
        let description = tool
            .description
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| format!("Missing description for MCP tool {}", tool.name))?;
        let params = format_parameters(tool.input_schema.as_ref())?;
        writeln!(
            table,
            "| `{}` | {} | {} |",
            tool.name.replace('|', "\\|"),
            params.replace('|', "\\|"),
            description.replace('\n', " ").replace('|', "\\|"),
        )?;
    }
    Ok(table)
}

fn format_parameters(schema: &Map<String, Value>) -> Result<String, Box<dyn Error>> {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Ok("—".to_owned());
    };
    if properties.is_empty() {
        return Ok("—".to_owned());
    }
    let required: HashSet<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let defs = schema
        .get("$defs")
        .or_else(|| schema.get("definitions"))
        .and_then(Value::as_object);

    let mut required_params: Vec<(&str, &Value)> = Vec::new();
    let mut optional_params: Vec<(&str, &Value)> = Vec::new();
    for (name, prop_schema) in properties {
        if required.contains(name.as_str()) {
            required_params.push((name.as_str(), prop_schema));
        } else {
            optional_params.push((name.as_str(), prop_schema));
        }
    }
    required_params.sort_by_key(|(name, _)| *name);
    optional_params.sort_by_key(|(name, _)| *name);

    let formatted = required_params
        .into_iter()
        .map(|(name, prop)| format!("`{name}` ({})", format_schema_type(prop, defs, 0)))
        .chain(
            optional_params
                .into_iter()
                .map(|(name, prop)| format!("`{name}?` ({})", format_schema_type(prop, defs, 0))),
        )
        .collect::<Vec<_>>();
    Ok(formatted.join(", "))
}

fn format_schema_type(schema: &Value, defs: Option<&Map<String, Value>>, depth: usize) -> String {
    if depth > 8 {
        return "object".to_owned();
    }
    let Some(obj) = schema.as_object() else {
        return "any".to_owned();
    };
    if let Some(reference) = obj.get("$ref").and_then(Value::as_str) {
        let name = reference
            .strip_prefix("#/$defs/")
            .or_else(|| reference.strip_prefix("#/definitions/"));
        if let Some(target) = name.and_then(|name| defs.and_then(|map| map.get(name))) {
            return format_schema_type(target, defs, depth + 1);
        }
        return "object".to_owned();
    }
    if let Some(variants) = obj
        .get("anyOf")
        .or_else(|| obj.get("oneOf"))
        .and_then(Value::as_array)
    {
        let parts = variants
            .iter()
            .map(|variant| format_schema_type(variant, defs, depth + 1))
            .collect::<Vec<_>>();
        return parts.join(" | ");
    }
    match obj.get("type") {
        Some(Value::String(kind)) => format_single_type(kind, obj, defs, depth),
        Some(Value::Array(kinds)) => {
            let parts = kinds
                .iter()
                .filter_map(Value::as_str)
                .map(|kind| format_single_type(kind, obj, defs, depth))
                .collect::<Vec<_>>();
            if parts.is_empty() {
                "any".to_owned()
            } else {
                parts.join(" | ")
            }
        }
        _ if obj.contains_key("properties") => format_single_type("object", obj, defs, depth),
        _ => "any".to_owned(),
    }
}

fn format_single_type(
    kind: &str,
    obj: &Map<String, Value>,
    defs: Option<&Map<String, Value>>,
    depth: usize,
) -> String {
    match kind {
        "array" => match obj.get("items") {
            Some(items) => {
                let inner = format_schema_type(items, defs, depth + 1);
                if inner.contains(" | ") {
                    format!("({inner})[]")
                } else {
                    format!("{inner}[]")
                }
            }
            None => "array".to_owned(),
        },
        "object" => match obj.get("properties").and_then(Value::as_object) {
            Some(props) if !props.is_empty() => {
                let keys: Vec<&str> = props.keys().map(String::as_str).collect();
                format!("{{{}}}", keys.join(", "))
            }
            _ => "object".to_owned(),
        },
        other => other.to_owned(),
    }
}

pub fn capture_sql_example(output: &Path) -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    crate::tour::verify_capture_files(&root)?;
    let files = crate::tour::CAPTURE_FILES
        .iter()
        .map(|file| root.join(file).to_string_lossy().into_owned())
        .collect();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let response = runtime.block_on(async {
        let (session, worker) = Session::spawn(Settings::default());
        let load = session
            .call(Call::LoadDataset(DatasetRequest {
                reference: serde_json::json!("hg38"),
                files,
            }))
            .await;
        let query = match load {
            Ok(_) => session.call(Call::Query(example_query())).await,
            Err(error) => Err(error),
        };
        session.shutdown().await;
        let worker_result = worker.await;
        let response = query?;
        worker_result??;
        Ok::<_, Box<dyn Error>>(response)
    })?;

    let row_count = response
        .get("row_count")
        .and_then(Value::as_u64)
        .ok_or("Missing row_count in SQL example response")?;
    let rows = response
        .get("rows")
        .and_then(Value::as_array)
        .ok_or("Missing rows in SQL example response")?;
    if row_count == 0 || rows.is_empty() {
        return Err("SQL example query returned no rows".into());
    }

    fs::create_dir_all(output)?;
    let example = SqlExample {
        request: example_query(),
        response,
    };
    fs::write(
        output.join("sql-example.json"),
        format!("{}\n", serde_json::to_string_pretty(&example)?),
    )?;
    Ok(())
}

pub fn render_sql_example(root: &Path) -> Result<String, Box<dyn Error>> {
    let bytes = fs::read(root.join("sql-example.json"))?;
    let example: SqlExample = serde_json::from_slice(&bytes)?;
    example.request.limit()?;
    if example.request.sql.trim().is_empty() {
        return Err("SQL example has an empty query".into());
    }
    if example.request.region.is_none() {
        return Err("SQL example is missing a region".into());
    }
    let response_obj = example
        .response
        .as_object()
        .ok_or("SQL example response is not a JSON object")?;
    if !response_obj
        .get("columns")
        .and_then(Value::as_array)
        .is_some_and(|columns| !columns.is_empty())
    {
        return Err("SQL example response has no columns".into());
    }
    let rows = response_obj
        .get("rows")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())
        .ok_or("SQL example response has no rows")?;
    let row_count = response_obj
        .get("row_count")
        .and_then(Value::as_u64)
        .ok_or("SQL example response is missing row_count")?;
    if row_count as usize != rows.len() {
        return Err(format!(
            "SQL example row_count ({row_count}) does not match rows.len() ({})",
            rows.len()
        )
        .into());
    }
    if !response_obj.get("truncated").is_some_and(Value::is_boolean) {
        return Err("SQL example response is missing truncated flag".into());
    }

    let request_json = serde_json::to_string_pretty(&example.request)?;
    let response_json = format_response_json(response_obj)?;
    Ok(format!(
        "**Request (`query`)**\n\n```json\n{request_json}\n```\n\n**Response**\n\n```json\n{response_json}\n```\n"
    ))
}

fn format_response_json(obj: &Map<String, Value>) -> Result<String, Box<dyn Error>> {
    let ordered_keys = [
        "region",
        "columns",
        "rows",
        "row_count",
        "truncated",
        "warnings",
    ];
    let mut keys: Vec<&str> = ordered_keys
        .into_iter()
        .filter(|key| obj.contains_key(*key))
        .collect();
    for key in obj.keys() {
        if !ordered_keys.contains(&key.as_str()) {
            keys.push(key.as_str());
        }
    }

    let mut out = String::from("{\n");
    for (index, key) in keys.iter().enumerate() {
        let value = &obj[*key];
        write!(out, "  {}: ", serde_json::to_string(key)?)?;
        match (*key, value) {
            ("columns" | "rows" | "warnings", Value::Array(items)) => {
                if items.is_empty() {
                    out.push_str("[]");
                } else {
                    out.push_str("[\n");
                    for (item_index, item) in items.iter().enumerate() {
                        write!(out, "    {}", compact_json(item)?)?;
                        if item_index + 1 < items.len() {
                            out.push(',');
                        }
                        out.push('\n');
                    }
                    out.push_str("  ]");
                }
            }
            _ => {
                let pretty = serde_json::to_string_pretty(value)?;
                for (line_index, line) in pretty.lines().enumerate() {
                    if line_index > 0 {
                        out.push('\n');
                        out.push_str("  ");
                    }
                    out.push_str(line);
                }
            }
        }
        if index + 1 < keys.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push('}');
    Ok(out)
}

fn compact_json(value: &Value) -> Result<String, Box<dyn Error>> {
    match value {
        Value::Array(items) => {
            let parts = items
                .iter()
                .map(compact_json)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(format!("[{}]", parts.join(", ")))
        }
        Value::Object(map) => {
            let parts = map
                .iter()
                .map(|(key, val)| {
                    Ok::<_, Box<dyn Error>>(format!(
                        "{}: {}",
                        serde_json::to_string(key)?,
                        compact_json(val)?
                    ))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(format!("{{{}}}", parts.join(", ")))
        }
        _ => Ok(serde_json::to_string(value)?),
    }
}
