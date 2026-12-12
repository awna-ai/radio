use serde_json::Value;

pub fn contained(recorded: &Value, actual: &Value, key: &str) -> bool {
    matches(recorded, actual, key, false)
}

pub fn exact(recorded: &Value, actual: &Value) -> bool {
    matches(recorded, actual, "", true)
}

fn matches(recorded: &Value, actual: &Value, key: &str, exact: bool) -> bool {
    match (recorded, actual) {
        (Value::String(s), Value::Number(n)) if s == "<time>" => n
            .as_f64()
            .is_some_and(|time| time.is_finite() && (1e9..=1e11).contains(&time)),
        (Value::String(s), Value::String(_)) if s == "<string>" => true,
        (Value::Object(expected), Value::Object(got)) => {
            (!exact || expected.len() == got.len())
                && expected.iter().all(|(key, value)| {
                    got.get(key)
                        .is_some_and(|actual| matches(value, actual, key, exact))
                })
        }
        (Value::Array(expected), Value::Array(got)) if ["ops", "majors"].contains(&key) => {
            expected.iter().all(|value| got.contains(value))
        }
        (Value::Array(expected), Value::Array(got)) => {
            expected.len() == got.len()
                && expected
                    .iter()
                    .zip(got)
                    .all(|(value, actual)| matches(value, actual, "", exact))
        }
        _ => recorded == actual,
    }
}

#[test]
fn matching_is_additive_but_preserves_order_values_and_types() {
    use serde_json::json;
    assert!(contained(
        &json!({"a":"<time>","b":"<string>","ops":["hello"],"majors":[1]}),
        &json!({"a":1.7e9,"b":"ok","ops":["new","hello"],"majors":[2,1],"extra":true}),
        ""
    ));
    for (recorded, actual) in [
        (json!({"a":1}), json!({"b":1})),
        (json!([1, 2]), json!([2, 1])),
        (json!([1]), json!([1, 2])),
        (json!("<time>"), json!("1")),
        (json!("<time>"), json!(1.7e12)),
        (json!("<time>"), json!(0)),
        (json!("<time>"), json!(999999999)),
        (json!("<time>"), json!(100000000001_u64)),
        (json!("<string>"), json!(1)),
        (json!(true), json!(false)),
        (json!({"ops":["hello"]}), json!({"ops":[]})),
        (json!({"majors":[1]}), json!({"majors":[2]})),
    ] {
        assert!(!contained(&recorded, &actual, ""), "{recorded} {actual}");
    }
}

#[test]
fn exact_matching_keeps_placeholders_and_requires_all_object_keys() {
    use serde_json::json;
    let recorded = json!({"nested":{"at":"<time>","name":"<string>"}});
    let actual = json!({"nested":{"at":1.7e9,"name":"fern"}});
    assert!(exact(&recorded, &actual));
    assert!(contained(&recorded, &actual, ""));
    let extra = json!({"nested":{"at":1.7e9,"name":"fern","extra":true}});
    assert!(!exact(&recorded, &extra));
    assert!(contained(&recorded, &extra, ""));
    let missing = json!({"nested":{"at":1.7e9}});
    assert!(!exact(&recorded, &missing));
    assert!(!contained(&recorded, &missing, ""));
    assert!(exact(
        &json!({"ops":["hello"],"majors":[1]}),
        &json!({"ops":["new","hello"],"majors":[2,1]})
    ));
    for (recorded, actual) in [
        (json!([1, 2]), json!([2, 1])),
        (json!([1]), json!([1, 2])),
        (json!([{"a":1}]), json!([{"a":1,"extra":true}])),
        (json!("<time>"), json!(0)),
        (json!("<time>"), json!("1")),
        (json!("<string>"), json!(1)),
    ] {
        assert!(!exact(&recorded, &actual), "{recorded} {actual}");
    }
}
