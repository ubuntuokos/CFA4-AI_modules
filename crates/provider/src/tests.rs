use super::*;

fn endpoint(declaration: Declaration) -> Endpoint {
    Endpoint {
        id: "ollama".into(),
        display_name: "Ollama".into(),
        address: Address::Local(LocalAddress { host: Loopback::V4, port: 11434 }),
        declaration,
        needs_key: false,
    }
}

#[test]
fn only_loopback_addresses_parse() {
    assert_eq!(LocalAddress::parse("http://127.0.0.1:11434").map(|a| a.to_string()), Ok("127.0.0.1:11434".into()));
    assert_eq!(LocalAddress::parse("http://localhost:1234/v1").map(|a| a.to_string()), Ok("127.0.0.1:1234".into()));
    assert_eq!(LocalAddress::parse("http://[::1]:8000/").map(|a| a.to_string()), Ok("[::1]:8000".into()));
    for url in [
        "https://127.0.0.1:1",
        "http://192.168.1.2:11434",
        "http://example.com:80",
        "http://127.0.0.1",
        "http://127.0.0.1:0",
        "http://127.0.0.1:+80",
        "http://127.0.0.1:70000",
        "http://user@127.0.0.1:80",
        "http://127.0.0.1.example.com:80",
        "http://127.0.0.1:80/v1/chat",
        "http://127.0.0.1:80 ",
        "http://127.0.0.1:80\r\nX: y",
    ] {
        assert!(LocalAddress::parse(url).is_err(), "{url}");
    }
}

#[test]
fn an_undeclared_endpoint_is_a_gateway_and_is_refused() {
    let e = endpoint(Declaration::Undeclared);
    assert_eq!(e.class("llama3", false), EndpointClass::Gateway);
    assert_eq!(e.admit("llama3", false), Err(PolicyError::Gateway("ollama".into())));
}

#[test]
fn a_cloud_model_is_external_even_on_a_declared_local_server() {
    let e = endpoint(Declaration::LocalServer);
    assert_eq!(e.admit("llama3:8b", false), Ok(()));
    for model in ["gpt-oss:120b-cloud", "gemma4:cloud", "x:CLOUD"] {
        assert_eq!(e.class(model, false), EndpointClass::External, "{model}");
        assert!(e.admit(model, false).is_err(), "{model}");
    }
    assert_eq!(e.class("renamed:latest", true), EndpointClass::External);
    assert_eq!(e.class("cloud", false), EndpointClass::LocalServer, "a name is not a tag");
    assert!(e.admit("", false).is_err());
    assert!(e.admit(&"m".repeat(MAX_MODEL_NAME + 1), false).is_err());
}

#[test]
fn a_stored_set_is_validated() {
    let one = serde_json::to_value(endpoint(Declaration::LocalServer)).expect("json");
    let twice = serde_json::Value::Array(vec![one.clone(), one.clone()]);
    assert!(serde_json::from_value::<EndpointSet>(twice).is_err());
    let mut bad = one.clone();
    bad["id"] = "../x".into();
    assert!(serde_json::from_value::<EndpointSet>(serde_json::Value::Array(vec![bad])).is_err());
    let mut undeclared = one;
    undeclared.as_object_mut().expect("object").remove("declaration");
    let set: EndpointSet = serde_json::from_value(serde_json::Value::Array(vec![undeclared])).expect("set");
    assert_eq!(set.all()[0].declaration, Declaration::Undeclared);
    assert!(set.get("other").is_err());
}

#[test]
fn a_claim_does_not_replace_a_measurement() {
    let mut known = Capabilities { tool_calls: Some(Sourced::measured(false)), ..Capabilities::default() };
    known.update(&Capabilities { tool_calls: Some(Sourced::claimed(true)), context_tokens: Some(Sourced::claimed(4096)), ..Capabilities::default() });
    assert_eq!(known.tool_calls, Some(Sourced::measured(false)));
    assert_eq!(known.context_tokens, Some(Sourced::claimed(4096)));
    known.update(&Capabilities::default());
    assert_eq!(known.context_tokens, Some(Sourced::claimed(4096)));
    assert_eq!(known.image_input, None);
}
