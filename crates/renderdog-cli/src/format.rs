use serde_json::Value;
use std::{
    collections::BTreeSet,
    io::{self, Write},
};
fn cell(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(s) => s
            .replace('\t', "\\t")
            .replace('\n', "\\n")
            .replace('\r', "\\r"),
        _ => v.to_string(),
    }
}
fn rows(out: &mut impl Write, items: &[Value]) -> io::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    if !items.iter().all(Value::is_object) {
        for item in items {
            writeln!(out, "{}", cell(item))?;
        }
        return Ok(());
    }
    let keys = items
        .iter()
        .filter_map(Value::as_object)
        .flat_map(|m| m.keys().map(String::as_str))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    writeln!(out, "{}", keys.join("\t"))?;
    for item in items {
        writeln!(
            out,
            "{}",
            keys.iter()
                .map(|k| cell(&item[*k]))
                .collect::<Vec<_>>()
                .join("\t")
        )?;
    }
    Ok(())
}
pub fn print(v: &Value, json: bool, doctor: bool) -> io::Result<()> {
    let mut out = io::stdout().lock();
    if json {
        return writeln!(out, "{v}");
    }
    match v {
        Value::Array(items) => rows(&mut out, items),
        Value::Object(map) => {
            for (key, value) in map {
                if doctor && key == "warnings" {
                    continue;
                }
                if let Some(items) = value.as_array()
                    && !items.is_empty()
                    && items.iter().all(Value::is_object)
                {
                    rows(&mut out, items)?;
                } else {
                    writeln!(out, "{key}\t{}", cell(value))?;
                }
            }
            Ok(())
        }
        Value::String(s) => writeln!(out, "{s}"),
        _ => writeln!(out, "{v}"),
    }
}
