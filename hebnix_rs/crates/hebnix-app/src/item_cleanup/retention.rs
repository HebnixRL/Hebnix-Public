//! Native owning-client product rules. No forced playlist or packet edits.
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Configure only registered product IDs. Existing unrelated rules are retained.
pub(crate) fn apply(root: &mut Value, products: &BTreeSet<i32>, finishes: &BTreeSet<i32>) -> bool {
    if products.is_empty() { return false; }
    let Some(config) = root.get_mut("ProductsConfig").and_then(Value::as_object_mut) else { return false; };
    if config.get("Class").and_then(Value::as_str).is_some_and(|class| class != "ProductsConfig_TA") { return false; }
    let rules = config.entry("ProhibitedProducts").or_insert_with(|| json!([]));
    let Some(rules) = rules.as_array_mut() else { return false; };
    let mut changed = false;
    for &id in products.iter().filter(|&&id| id > 0) {
        let position = rules.iter().position(|rule| rule["ProhibitedID"].as_i64() == Some(i64::from(id)));
        let position = position.unwrap_or_else(|| {
            rules.push(json!({"ProhibitedID": id}));
            changed = true;
            rules.len() - 1
        });
        let Some(rule) = rules[position].as_object_mut() else { continue; };
        if rule.get("bShowForOwningClient") != Some(&Value::Bool(true)) {
            rule.insert("bShowForOwningClient".into(), Value::Bool(true));
            changed = true;
        }
        // Distinct defaults trigger the native owner restore for painted stock
        // bodies and finishes. The fallback chains must remain acyclic.
        let fallback = if finishes.contains(&id) {
            match id { 270 => 273, 273 => 0, _ => 270 }
        } else if id == 23 { 24 } else { 0 };
        let replacement = rule.entry("Replacement").or_insert_with(|| json!({}));
        let Some(replacement) = replacement.as_object_mut() else { continue; };
        if replacement.get("ProductID").and_then(Value::as_i64) != Some(i64::from(fallback)) {
            replacement.insert("ProductID".into(), json!(fallback));
            changed = true;
        }
    }
    changed
}

