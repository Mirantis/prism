//! The items a check reports: JSON objects, each with a string or number `id`.

use serde_json::Value;

/// The most items one check may report, and one run handles.
pub const MAX_CHECK_ITEMS: usize = 100;
/// The longest item id, in UTF-16 units: the run's message names each item by it.
const MAX_ITEM_ID_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct CheckItem {
    pub id: String,
    /// The whole object, `id` included.
    pub data: Value,
}

/// The items of a check's output values, in order. Fails on a value that is not an
/// object with a string or number `id`, and on more than `MAX_CHECK_ITEMS` values.
pub fn items_from_values(values: Vec<Value>) -> Result<Vec<CheckItem>, String> {
    if values.len() > MAX_CHECK_ITEMS {
        return Err(format!(
            "The check reported {} items; it may report at most {MAX_CHECK_ITEMS}. Limit it to the newest items.",
            values.len()
        ));
    }
    values
        .into_iter()
        .map(|data| {
            let id = match data.get("id") {
                Some(Value::String(id)) if !id.is_empty() => id.clone(),
                Some(Value::Number(id)) => id.to_string(),
                _ => {
                    return Err(format!(
                        "Each item must be a JSON object with a string or number \"id\"; got {}",
                        crate::support::js::slice16(&data.to_string(), 0, 200)
                    ));
                }
            };
            if crate::support::js::len16(&id) > MAX_ITEM_ID_CHARS {
                return Err(format!(
                    "An item's \"id\" may be at most {MAX_ITEM_ID_CHARS} characters; got {}…",
                    crate::support::js::slice16(&id, 0, 50)
                ));
            }
            Ok(CheckItem { id, data })
        })
        .collect()
}

/// The items of a command's output: one JSON value per non-empty line.
pub fn items_from_lines(output: &str) -> Result<Vec<CheckItem>, String> {
    let values = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_str::<Value>(line).map_err(|_| {
                format!(
                    "Each output line must be one JSON object; this one is not: {}",
                    crate::support::js::slice16(line, 0, 200)
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    items_from_values(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_one_object_per_line_with_string_or_number_ids() {
        let items =
            items_from_lines("{\"id\": 7, \"title\": \"Fix\"}\n\n{\"id\": \"a-1\"}\n").unwrap();
        assert_eq!(
            items,
            vec![
                CheckItem {
                    id: "7".into(),
                    data: json!({ "id": 7, "title": "Fix" })
                },
                CheckItem {
                    id: "a-1".into(),
                    data: json!({ "id": "a-1" })
                },
            ]
        );
    }

    #[test]
    fn refuses_a_line_that_is_not_json_and_an_item_without_an_id() {
        assert!(
            items_from_lines("not json")
                .unwrap_err()
                .contains("not: not json")
        );
        assert!(
            items_from_values(vec![json!({ "title": "x" })])
                .unwrap_err()
                .contains("\"id\"")
        );
        assert!(items_from_values(vec![json!(5)]).is_err());
        let long_id = "x".repeat(MAX_ITEM_ID_CHARS + 1);
        assert!(
            items_from_values(vec![json!({ "id": long_id })])
                .unwrap_err()
                .contains("at most 200 characters")
        );
    }

    #[test]
    fn refuses_more_than_the_limit() {
        let values = (0..=MAX_CHECK_ITEMS)
            .map(|id| json!({ "id": id }))
            .collect();
        assert!(
            items_from_values(values)
                .unwrap_err()
                .contains("at most 100")
        );
    }
}
