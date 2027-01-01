use crate::*;

const P1: &str = "11111111-1111-1111-1111-111111111111";
const P2: &str = "22222222-2222-2222-2222-222222222222";

fn project(id: &str) -> ProjectId {
    ProjectId::parse(id).unwrap()
}

fn consent(endpoint: &str, destination: &str, data: DataClass) -> Consent {
    Consent { project: project(P1), endpoint: endpoint.into(), destination: destination.into(), data }
}

fn admit(class: EndpointClass, id: &str, destination: &str, origins: &[DataOrigin], set: &ConsentSet) -> Result<(), SendRefusal> {
    let p = project(id);
    Outgoing { class, project: Some(&p), endpoint: "proxy", destination, origins }.admit(set)
}

#[test]
fn private_data_goes_nowhere_and_media_only_to_a_local_server() {
    let set = ConsentSet::default();
    for origin in [DataOrigin::Secret, DataOrigin::OutsideProject, DataOrigin::OtherProject, DataOrigin::Unknown] {
        for class in [EndpointClass::LocalServer, EndpointClass::Gateway, EndpointClass::External] {
            assert_eq!(admit(class, P1, "a", &[DataOrigin::TypedByUser, origin], &set), Err(SendRefusal::Private));
        }
    }
    assert_eq!(admit(EndpointClass::LocalServer, P1, "a", &[DataOrigin::ProjectMedia], &set), Ok(()));
    assert_eq!(admit(EndpointClass::External, P1, "a", &[DataOrigin::ProjectMedia], &set), Err(SendRefusal::Media));
    assert_eq!(admit(EndpointClass::External, P1, "a", &[], &set), Err(SendRefusal::Unclassified));
}

#[test]
fn consent_is_per_project_endpoint_address_and_class() {
    let mut set = ConsentSet::default();
    set.grant(consent("proxy", "127.0.0.1:8082", DataClass::UserText)).unwrap();
    let typed = [DataOrigin::TypedByUser];
    let both = [DataOrigin::TypedByUser, DataOrigin::ProjectText];
    assert_eq!(admit(EndpointClass::Gateway, P1, "127.0.0.1:8082", &typed, &set), Ok(()));
    assert_eq!(admit(EndpointClass::Gateway, P2, "127.0.0.1:8082", &typed, &set), Err(SendRefusal::NoConsent(DataClass::UserText)));
    assert_eq!(admit(EndpointClass::Gateway, P1, "127.0.0.1:9000", &typed, &set), Err(SendRefusal::NoConsent(DataClass::UserText)));
    assert_eq!(admit(EndpointClass::Gateway, P1, "127.0.0.1:8082", &both, &set), Err(SendRefusal::NoConsent(DataClass::ProjectText)));
    assert!(set.revoke(&consent("proxy", "127.0.0.1:8082", DataClass::UserText)));
    assert_eq!(admit(EndpointClass::Gateway, P1, "127.0.0.1:8082", &typed, &set), Err(SendRefusal::NoConsent(DataClass::UserText)));
}

#[test]
fn nothing_can_grant_private_or_media_and_ids_are_checked() {
    let mut set = ConsentSet::default();
    assert!(set.grant(consent("proxy", "x", DataClass::Private)).is_err());
    assert!(set.grant(consent("proxy", "x", DataClass::Media)).is_err());
    assert!(set.grant(consent("", "x", DataClass::UserText)).is_err());
    assert!(ProjectId::parse("not-a-uuid").is_err());
    assert!(serde_json::from_str::<ProjectId>("\"nope\"").is_err());
}

fn endpoints() -> EndpointSet {
    let endpoint = |id: &str, port, declaration| Endpoint {
        id: id.into(),
        display_name: id.into(),
        address: Address::Local(LocalAddress { host: Loopback::V4, port }),
        declaration,
        needs_key: false,
    };
    let mut set = EndpointSet::default();
    set.add(endpoint("proxy", 8082, Declaration::Undeclared)).unwrap();
    set.add(endpoint("local", 11434, Declaration::LocalServer)).unwrap();
    set
}

fn chain() -> FallbackChain {
    let candidate = |e: &str| Candidate { endpoint: e.into(), model: "m".into() };
    FallbackChain { enabled: true, order: vec![candidate("gone"), candidate("proxy"), candidate("local")] }
}

#[test]
fn fallback_skips_what_has_no_consent_and_never_repeats_a_request_that_may_have_run() {
    let p = project(P1);
    let origins = [DataOrigin::TypedByUser];
    let mut retry = Retry { delivery: Delivery::NotSent, project: Some(&p), origins: &origins, tried: &[] };
    let (set, chain) = (endpoints(), chain());
    let mut consents = ConsentSet::default();
    assert_eq!(chain.next(&retry, &set, &consents).map(|c| c.endpoint.as_str()), Some("local"));
    consents.grant(consent("proxy", "127.0.0.1:8082", DataClass::UserText)).unwrap();
    assert_eq!(chain.next(&retry, &set, &consents).map(|c| c.endpoint.as_str()), Some("proxy"));
    retry.delivery = Delivery::Unknown;
    assert_eq!(chain.next(&retry, &set, &consents), None);
    retry.delivery = Delivery::Refused;
    let tried = ["proxy".to_owned(), "local".to_owned()];
    retry.tried = &tried;
    assert_eq!(chain.next(&retry, &set, &consents), None);
    let off = FallbackChain { enabled: false, ..chain.clone() };
    retry.tried = &[];
    assert_eq!(off.next(&retry, &set, &consents), None);
}

#[test]
fn a_cost_is_an_estimate_or_unknown() {
    let price = Price { input_per_mtok: 3_000_000, output_per_mtok: 15_000_000 };
    assert_eq!(price.estimate(Some(1_000_000), Some(0)), Some(3_000_000));
    assert_eq!(price.estimate(Some(1), Some(0)), Some(3));
    assert_eq!(price.estimate(None, Some(1)), None);
    assert_eq!(Price { input_per_mtok: u64::MAX, output_per_mtok: u64::MAX }.estimate(Some(u64::MAX), Some(u64::MAX)), Some(u64::MAX));
}
