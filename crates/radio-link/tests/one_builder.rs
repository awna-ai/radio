use std::{fs, path::Path};

fn contains_forbidden(source: &str, forbidden: &str) -> bool {
    source.match_indices(forbidden).any(|(offset, _)| {
        forbidden != concat!("Builder::", "new(")
            // The standard library's thread builder is not a transport builder.
            || (!source[..offset].ends_with("std::thread::")
                && source[..offset]
                    .chars()
                    .next_back()
                    .is_none_or(|ch| !ch.is_alphanumeric() && ch != '_'))
    })
}

#[test]
fn thread_builder_is_not_a_transport_builder() {
    let forbidden = concat!("Builder::", "new(");
    assert!(!contains_forbidden(
        "std::thread::Builder::new()",
        forbidden
    ));
    assert!(contains_forbidden(
        "iroh::endpoint::Builder::new(",
        forbidden
    ));
    assert!(contains_forbidden("Builder::new(", forbidden));
    assert!(contains_forbidden("my_thread::Builder::new(", forbidden));
    assert!(contains_forbidden("thread::Builder::new(", forbidden));
}

fn scan(dir: &Path, builder: &Path, own: &Path, manifest: &Path, hostile: &Path, raw: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap() == "target" {
            continue;
        }
        if path.is_dir() {
            scan(&path, builder, own, manifest, hostile, raw);
        } else if path.file_name().unwrap() == "Cargo.toml" && path != manifest {
            let source = fs::read_to_string(&path).unwrap();
            assert!(
                !source.contains("iroh"),
                "{}: transport dependency outside its crate",
                path.display()
            );
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && path != own
            && path != hostile
            && path != raw
        {
            let source = fs::read_to_string(&path).unwrap();
            assert!(
                !source.contains(concat!("into_", "0rtt")),
                "{}",
                path.display()
            );
            if !path.components().any(|part| part.as_os_str() == "tests")
                && !path
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .ends_with("_tests")
            {
                assert!(
                    !source.contains(concat!("insecure_", "skip_verify")),
                    "{}: certificate verification bypass",
                    path.display()
                );
            }
            if path == builder {
                assert_eq!(
                    source.matches(concat!("Endpoint::", "builder")).count(),
                    1,
                    "{}",
                    path.display()
                );
                for required in [
                    concat!(".max_tls_", "tickets(0)"),
                    concat!("RelayMode::", "Disabled"),
                    concat!("RelayMode::", "Custom"),
                    "NET_ALPN",
                    "NET_JOIN_ALPN",
                    "captive_portal_check = false",
                    "https_probes = true",
                    "iroh::RelayConfig::new(url, None)",
                    concat!("PortmapperConfig::", "Disabled"),
                    concat!(".clear_ip_", "transports()"),
                    ".hooks(",
                    "max_concurrent_uni_streams(1",
                    ".address_lookup(lookup)",
                    "GOSSIP_ALPN",
                    "JOIN_ALPN",
                    ".datagram_receive_buffer_size(None)",
                ] {
                    assert!(
                        source.contains(required),
                        "{}: missing {required}",
                        path.display()
                    );
                }
                for forbidden in [
                    concat!("proxy", "_"),
                    concat!("key", "log("),
                    concat!("bind_addr_", "with_opts"),
                    concat!(".pre", "set("),
                    concat!("Builder::", "new("),
                    concat!("add_custom_", "transport("),
                    concat!("external_", "addr("),
                ] {
                    assert!(
                        !contains_forbidden(&source, forbidden),
                        "{}: {forbidden}",
                        path.display()
                    );
                }
            } else {
                for forbidden in [
                    concat!("Endpoint::", "builder"),
                    concat!("Endpoint::", "bind("),
                    concat!("Endpoint::", "empty_builder"),
                    concat!("Builder::", "empty("),
                    concat!("presets", "::"),
                    concat!("Builder::", "new("),
                    concat!(".pre", "set("),
                ] {
                    assert!(
                        !contains_forbidden(&source, forbidden),
                        "{}: {forbidden}",
                        path.display()
                    );
                }
            }
        }
    }
}
#[test]
fn only_one_endpoint_builder_and_no_early_data() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let manifest = crates.parent().unwrap().join("Cargo.toml");
    let source = fs::read_to_string(&manifest).unwrap();
    assert!(
        !source.contains("iroh"),
        "{}: transport dependency outside its crate",
        manifest.display()
    );
    let hostile = crates.join("radio-link/tests/hostile.rs");
    let raw = crates.join("radio-link/tests/common/hostile.rs");
    assert!(raw.is_file());
    assert!(hostile.is_file());
    assert_eq!(
        hostile.parent(),
        Some(crates.join("radio-link/tests").as_path())
    );
    scan(
        crates,
        &crates.join("radio-link/src/endpoint.rs"),
        &crates.join("radio-link/tests/one_builder.rs"),
        &crates.join("radio-link/Cargo.toml"),
        &hostile,
        &raw,
    );
}

fn enables_relay(source: &str) -> bool {
    let mut chars = source.chars();
    while let Some(quote) = chars.next() {
        if quote == '#' {
            for ch in chars.by_ref() {
                if ch == '\n' {
                    break;
                }
            }
            continue;
        }
        if quote != '"' && quote != '\'' {
            continue;
        }
        let mut token = String::new();
        while let Some(ch) = chars.next() {
            if ch == quote {
                break;
            }
            if quote == '"' && ch == '\\' {
                match chars.next() {
                    Some(escape @ ('u' | 'U')) => {
                        let digits: String = chars
                            .by_ref()
                            .take(if escape == 'u' { 4 } else { 8 })
                            .collect();
                        if let Some(decoded) = u32::from_str_radix(&digits, 16)
                            .ok()
                            .and_then(char::from_u32)
                        {
                            token.push(decoded);
                        }
                    }
                    Some(escaped) => token.push(escaped),
                    None => break,
                }
            } else {
                token.push(ch);
            }
        }
        // Feature forwarding can name any dependency alias, including optional ones.
        if token == "relay" || token.ends_with("/relay") {
            return true;
        }
    }
    false
}

#[test]
fn relay_feature_is_recognized() {
    assert!(enables_relay(
        r#"radio-link = { path = "../radio-link", features = ["relay"] }"#
    ));
    assert!(!enables_relay(r#"radio-link = { path = "../radio-link" }"#));
}

#[test]
fn comments_cannot_hide_relay_features() {
    assert!(enables_relay(
        "# \"\n[features]\ndefault = [\"radio-link/relay\"]"
    ));
    assert!(!enables_relay("# \"relay\"\n[features]\ndefault = []"));
}

#[test]
fn renamed_dependency_relay_feature_is_recognized() {
    assert!(enables_relay(
        r#"[dependencies]
link = { package = "radio-link", path = "../radio-link" }
[features]
default = ["link/relay"]"#
    ));
}

#[test]
fn optional_dependency_relay_feature_is_recognized() {
    assert!(enables_relay(r#"default = ["radio-link?/relay"]"#));
}

#[test]
fn escaped_relay_features_are_recognized() {
    for feature in [
        r#"features = ["r\u0065lay"]"#,
        r#"default = ["link/\U00000072elay"]"#,
    ] {
        assert!(enables_relay(feature), "{feature}");
    }
    assert!(!enables_relay(r#"default = ["link/relay-client"]"#));
}

fn scan_relay_features(dir: &Path, allowed: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .is_some_and(|name| name == "target" || name.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        if path.is_dir() {
            scan_relay_features(&path, allowed);
        } else if path.file_name().is_some_and(|name| name == "Cargo.toml") && path != allowed {
            assert!(
                !enables_relay(&fs::read_to_string(&path).unwrap()),
                "{} enables the relay",
                path.display()
            );
        }
    }
}

#[test]
fn only_the_relay_binary_enables_the_relay() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    scan_relay_features(root, &root.join("crates/radio-relay/Cargo.toml"));
}
