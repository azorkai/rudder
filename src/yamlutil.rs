//! YAML rendering, parsing, line diff and the server-side-apply body preparation.

use serde_json::Value;
use similar::{ChangeTag, TextDiff};

pub fn to_yaml(v: &Value) -> String {
    serde_norway::to_string(v).unwrap_or_else(|e| format!("# could not render YAML: {e}\n"))
}

pub fn from_yaml(text: &str) -> Result<Value, String> {
    let v: Value = serde_norway::from_str(text).map_err(|e| format!("YAML error: {e}"))?;
    if !v.is_object() {
        return Err("The document must be a YAML mapping (an object).".into());
    }
    Ok(v)
}

/// What the editor starts from: the live object without server bookkeeping noise.
pub fn editable(v: &Value) -> Value {
    let mut out = v.clone();
    if let Some(m) = out.get_mut("metadata").and_then(Value::as_object_mut) {
        m.remove("managedFields");
        m.remove("selfLink");
    }
    out
}

/// Body sent to the server: `status` and server-owned fields are dropped. `resourceVersion` stays,
/// so a concurrent change is rejected instead of silently overwritten.
pub fn apply_body(v: &Value) -> Value {
    let mut out = editable(v);
    if let Some(o) = out.as_object_mut() {
        o.remove("status");
    }
    if let Some(m) = out.get_mut("metadata").and_then(Value::as_object_mut) {
        m.remove("generation");
        m.remove("uid");
        m.remove("creationTimestamp");
    }
    out
}

/// The edited document must still describe the object that was opened.
pub fn check_identity(original: &Value, edited: &Value) -> Result<(), String> {
    for (label, path) in [
        ("apiVersion", "/apiVersion"),
        ("kind", "/kind"),
        ("metadata.name", "/metadata/name"),
        ("metadata.namespace", "/metadata/namespace"),
    ] {
        if original.pointer(path) != edited.pointer(path) {
            return Err(format!(
                "`{label}` was changed ({} -> {}). Editing may not rename or move an object; \
                 create a new object instead.",
                original
                    .pointer(path)
                    .map(Value::to_string)
                    .unwrap_or_else(|| "none".into()),
                edited
                    .pointer(path)
                    .map(Value::to_string)
                    .unwrap_or_else(|| "none".into()),
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Equal,
    Insert,
    Delete,
}

#[derive(Clone, Debug)]
pub struct DiffLine {
    pub tag: Tag,
    pub text: String,
    pub old_no: Option<usize>,
    pub new_no: Option<usize>,
}

pub fn diff_lines(old: &str, new: &str) -> Vec<DiffLine> {
    let d = TextDiff::from_lines(old, new);
    d.iter_all_changes()
        .map(|c| DiffLine {
            tag: match c.tag() {
                ChangeTag::Equal => Tag::Equal,
                ChangeTag::Insert => Tag::Insert,
                ChangeTag::Delete => Tag::Delete,
            },
            text: c.value().trim_end_matches('\n').to_string(),
            old_no: c.old_index().map(|i| i + 1),
            new_no: c.new_index().map(|i| i + 1),
        })
        .collect()
}

pub fn has_changes(lines: &[DiffLine]) -> bool {
    lines.iter().any(|l| l.tag != Tag::Equal)
}

/// Collapse long unchanged stretches: keep `ctx` lines around every change. Skipped runs become
/// a single `None`.
pub fn fold_context(lines: &[DiffLine], ctx: usize) -> Vec<Option<&DiffLine>> {
    let mut keep = vec![false; lines.len()];
    for (i, l) in lines.iter().enumerate() {
        if l.tag != Tag::Equal {
            let a = i.saturating_sub(ctx);
            let b = (i + ctx + 1).min(lines.len());
            for k in keep.iter_mut().take(b).skip(a) {
                *k = true;
            }
        }
    }
    let mut out = Vec::new();
    let mut skipping = false;
    for (i, l) in lines.iter().enumerate() {
        if keep[i] {
            out.push(Some(l));
            skipping = false;
        } else if !skipping {
            out.push(None);
            skipping = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dep() -> Value {
        json!({"apiVersion": "apps/v1", "kind": "Deployment",
            "metadata": {"name": "web", "namespace": "prod", "uid": "u", "generation": 3,
                "resourceVersion": "100", "managedFields": [{"manager": "kubectl"}]},
            "spec": {"replicas": 2}, "status": {"readyReplicas": 2}})
    }

    #[test]
    fn yaml_round_trip() {
        let text = to_yaml(&dep());
        assert!(text.contains("kind: Deployment"));
        let back = from_yaml(&text).unwrap();
        assert_eq!(back, dep());
        assert!(from_yaml("- a\n- b").is_err());
        assert!(from_yaml("a: [").is_err());
    }

    #[test]
    fn apply_body_drops_server_fields_but_keeps_resource_version() {
        let b = apply_body(&dep());
        assert!(b.get("status").is_none());
        assert!(b.pointer("/metadata/managedFields").is_none());
        assert!(b.pointer("/metadata/uid").is_none());
        assert_eq!(b.pointer("/metadata/resourceVersion"), Some(&json!("100")));
        assert_eq!(b.pointer("/spec/replicas"), Some(&json!(2)));
    }

    #[test]
    fn identity_check_blocks_renames() {
        let mut e = dep();
        assert!(check_identity(&dep(), &e).is_ok());
        e["metadata"]["name"] = json!("other");
        let err = check_identity(&dep(), &e).unwrap_err();
        assert!(err.contains("metadata.name"));
    }

    #[test]
    fn diff_marks_changed_lines() {
        let old = "a: 1\nb: 2\nc: 3\n";
        let new = "a: 1\nb: 5\nc: 3\n";
        let d = diff_lines(old, new);
        assert!(has_changes(&d));
        assert_eq!(d.iter().filter(|l| l.tag == Tag::Delete).count(), 1);
        assert_eq!(d.iter().filter(|l| l.tag == Tag::Insert).count(), 1);
        assert!(!has_changes(&diff_lines(old, old)));
    }

    #[test]
    fn fold_keeps_context_only() {
        let old: String = (0..40).map(|i| format!("k{i}: {i}\n")).collect();
        let new = old.replace("k20: 20", "k20: 99");
        let d = diff_lines(&old, &new);
        let folded = fold_context(&d, 2);
        assert!(folded.iter().any(Option::is_none));
        assert!(folded.len() < d.len());
        assert!(folded.iter().flatten().any(|l| l.text == "k20: 99"));
    }
}
