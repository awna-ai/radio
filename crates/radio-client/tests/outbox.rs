use radio_client::Response;
use serde_json::json;

#[test]
fn queued_post_answer_round_trips() {
    let value = json!({"ok":true,"queued":true,"post_id":"a".repeat(32)});
    let parsed = serde_json::from_value::<Response>(value.clone());
    assert!(parsed.is_ok(), "a queued post accepts its queued flag");
    assert_eq!(serde_json::to_value(parsed.unwrap()).unwrap(), value);
}

#[test]
fn cached_read_outbox_round_trips_all_states() {
    let mut posts = Vec::new();
    for (seq, delivered_at, unreachable) in [
        (None, None, false),
        (Some(3), Some(2.0), false),
        (None, None, true),
    ] {
        posts.push(json!({"kind":"post","post_id":"b".repeat(32),"author_host":"birch","author":{"kind":"human","name":"member"},"body":"Ready","sent_at":1.0,"seq":seq,"delivered_at":delivered_at,"unreachable":unreachable}));
    }
    let value = json!({"ok":true,"outbox":posts});
    let response: Response = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(response).unwrap(),
        value,
        "a cached read preserves every outbox state"
    );
}

#[test]
fn empty_outbox_and_ordinary_answers_keep_distinct_shapes() {
    for value in [
        json!({"ok":true,"outbox":[]}),
        json!({"ok":true,"seq":3}),
        json!({"ok":true,"delivered":2}),
    ] {
        let response: Response = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), value);
    }
}

#[test]
fn outbox_posts_refuse_unknown_fields() {
    let mut post = json!({"post_id":"c".repeat(32),"author_host":"birch","author":{"kind":"human","name":"member"},"body":"Ready","sent_at":1.0,"seq":null,"delivered_at":null,"unreachable":false});
    assert!(serde_json::from_value::<radio_client::OutboxPost>(post.clone()).is_ok());
    post["extra"] = json!(true);
    assert!(serde_json::from_value::<radio_client::OutboxPost>(post.clone()).is_err());
    post.as_object_mut().unwrap().remove("extra");
    post["author"]["extra"] = json!(true);
    assert!(serde_json::from_value::<radio_client::OutboxPost>(post).is_err());
}

#[test]
fn status_outbox_fields_round_trip_and_refuse_unknown_fields() {
    for (kind, line, expires) in [
        ("status_set", "Ready", Some(12.0)),
        ("status_clear", "state", None),
    ] {
        let mut value = json!({
            "kind":kind,"key":"state","post_id":"d".repeat(32),
            "author_host":"birch","author":{"kind":"human","name":"member"},
            "body":line,"sent_at":1.0,"seq":null,"delivered_at":null,"unreachable":false
        });
        if let Some(expires) = expires {
            value["expires_at"] = json!(expires);
        }
        let parsed = serde_json::from_value::<radio_client::OutboxPost>(value.clone());
        assert!(
            parsed.is_ok(),
            "a waiting status edit accepts its kind, key and expiry"
        );
        assert_eq!(serde_json::to_value(parsed.unwrap()).unwrap(), value);
        value["extra"] = json!(true);
        assert!(serde_json::from_value::<radio_client::OutboxPost>(value).is_err());
    }
}

#[test]
fn an_outbox_entry_without_a_kind_is_a_post() {
    let post = json!({"post_id":"e".repeat(32),"author_host":"birch","author":{"kind":"human","name":"member"},"body":"Ready","sent_at":1.0,"seq":null,"delivered_at":null,"unreachable":false});
    let parsed: radio_client::OutboxPost = serde_json::from_value(post).unwrap();
    assert_eq!(parsed.kind, "post");
    assert_eq!(parsed.key, None);
}
