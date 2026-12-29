//! The database-free half of the plan's isolation tests (chapter 10.1: 1, 2, 3, 5, 9, 10, 13, 14).

use cfa4_pmem::*;
use chrono::{DateTime, TimeZone, Utc};

const P1: &str = "01930000-0000-7000-8000-000000000001";
const P2: &str = "01930000-0000-7000-8000-000000000002";
const S1: &str = "01930000-0000-7000-8000-0000000000a1";
const S2: &str = "01930000-0000-7000-8000-0000000000a2";

fn project(s: &str) -> ProjectUuid {
    ProjectUuid::parse(s).unwrap()
}

fn record_id(n: u32) -> RecordId {
    RecordId::parse(&format!("01930000-0000-7000-9000-{n:012}")).unwrap()
}

fn entry(p: &str, s: &str) -> SpaceEntry {
    SpaceEntry { memory_space_uuid: MemorySpaceUuid::parse(s).unwrap(), project_uuid: project(p), state: SpaceState::Active }
}

fn ctx(p: &str, s: &str) -> ProjectContext {
    ProjectContext::verify(&project(p), Some(&entry(p, s))).unwrap()
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 28, 12, 0, 0).unwrap()
}

fn new_record(knowledge: KnowledgeType) -> NewRecord {
    NewRecord {
        category: Category::Decision,
        knowledge,
        content: "25 fps".into(),
        source: "user".into(),
        valid_from: None,
        valid_to: None,
        provenance: Provenance::default(),
    }
}

fn record(c: &ProjectContext, n: u32) -> Record {
    new_record(KnowledgeType::Observation).into_record(c, record_id(n), now()).unwrap()
}

#[test]
fn only_canonical_uuid_v7_identifies_a_project() {
    for bad in
        ["", "Untitled", "../../etc", "01930000-0000-4000-8000-000000000001", "01930000-0000-7000-C000-000000000001", "01930000-0000-7000-8000-00000000000A"]
    {
        assert_eq!(ProjectUuid::parse(bad), Err(PmemError::BadId("project_uuid")), "{bad}");
    }
    assert!(serde_json::from_str::<ProjectUuid>("\"nope\"").is_err());
    assert_eq!(serde_json::to_string(&project(P1)).unwrap(), format!("\"{P1}\""));
}

#[test]
fn a_context_needs_the_registered_active_space_of_this_project() {
    assert_eq!(ProjectContext::verify(&project(P1), None), Err(PmemError::UnknownProject));
    assert_eq!(ProjectContext::verify(&project(P1), Some(&entry(P2, S2))), Err(PmemError::ForeignSpace));
    let waiting = SpaceEntry { state: SpaceState::AwaitingUser, ..entry(P1, S1) };
    assert_eq!(ProjectContext::verify(&project(P1), Some(&waiting)), Err(PmemError::SpaceUnresolved));
    let dir = ctx(P1, S1).memory_dir(std::path::Path::new("/home/u/.local/share")).unwrap();
    assert!(dir.ends_with(format!("cfa4/project-memory/{S1}")));
    for bad in ["relative", "/home/u/../x"] {
        assert!(ctx(P1, S1).memory_dir(std::path::Path::new(bad)).is_err(), "{bad}");
    }
}

#[test]
fn same_content_in_two_projects_never_crosses() {
    let (a, b) = (ctx(P1, S1), ctx(P2, S2));
    let (ra, rb) = (record(&a, 1), record(&b, 2));
    assert_eq!(a.check(&rb.project_uuid, &rb.memory_space_uuid), Err(PmemError::CrossSpace));
    assert_eq!(Link::between(&a, &ra, &rb), Err(PmemError::CrossSpace));
    assert_eq!(ra.moved(&b, RecordState::Rejected, Actor::User, false, None, now()), Err(PmemError::CrossSpace));
    assert_eq!(ra.moved(&a, RecordState::Superseded, Actor::User, false, Some(&rb), now()), Err(PmemError::CrossSpace));
    assert!(Link::between(&a, &ra, &record(&a, 3)).is_ok());
}

#[test]
fn nothing_unchecked_becomes_a_fact() {
    let a = ctx(P1, S1);
    assert_eq!(new_record(KnowledgeType::VerifiedFact).into_record(&a, record_id(1), now()), Err(PmemError::UnprovenFact));
    let r = record(&a, 1);
    assert_eq!(r.state, RecordState::Generated);
    for actor in [Actor::Agent, Actor::System, Actor::Validator] {
        assert_eq!(r.moved(&a, RecordState::UserConfirmed, actor, true, None, now()), Err(PmemError::HumanOnly));
    }
    assert!(r.moved(&a, RecordState::Validated, Actor::Validator, true, None, now()).is_err(), "validation skips pending");
    let pending = r.moved(&a, RecordState::PendingValidation, Actor::System, false, None, now()).unwrap();
    assert!(pending.moved(&a, RecordState::Validated, Actor::Agent, true, None, now()).is_err());
    assert_eq!(pending.moved(&a, RecordState::Validated, Actor::Validator, false, None, now()), Err(PmemError::NoEvidence));
    let ok = pending.moved(&a, RecordState::Validated, Actor::Validator, true, None, now()).unwrap();
    assert_eq!((ok.state, ok.version), (RecordState::Validated, 3));
}

#[test]
fn confirmed_records_are_the_users_and_final_states_stay() {
    let a = ctx(P1, S1);
    let confirmed = record(&a, 1).moved(&a, RecordState::UserConfirmed, Actor::User, false, None, now()).unwrap();
    let successor = record(&a, 2);
    for actor in [Actor::Agent, Actor::System, Actor::Validator] {
        assert_eq!(confirmed.moved(&a, RecordState::Rejected, actor, false, None, now()), Err(PmemError::HumanOnly));
        assert_eq!(confirmed.moved(&a, RecordState::Superseded, actor, false, Some(&successor), now()), Err(PmemError::HumanOnly));
    }
    assert_eq!(confirmed.moved(&a, RecordState::Superseded, Actor::User, false, None, now()), Err(PmemError::Invalid("successor")));
    let old = confirmed.moved(&a, RecordState::Superseded, Actor::User, false, Some(&successor), now()).unwrap();
    assert_eq!(old.superseded_by, Some(record_id(2)));
    for to in [RecordState::Generated, RecordState::UserConfirmed, RecordState::Conflicted] {
        assert!(old.moved(&a, to, Actor::User, true, None, now()).is_err(), "{to:?}");
    }
}

#[test]
fn a_transfer_is_an_approved_preview_and_new_copies() {
    let (a, b) = (ctx(P1, S1), ctx(P2, S2));
    let records = vec![record(&a, 1), record(&a, 2)];
    assert!(TransferPlan::new(a.clone(), a.clone(), records.clone()).is_err());
    assert!(TransferPlan::new(a.clone(), b.clone(), vec![record(&b, 3)]).is_err());
    assert!(TransferPlan::new(a.clone(), b.clone(), Vec::new()).is_err());
    let plan = TransferPlan::new(a.clone(), b.clone(), records.clone()).unwrap();
    let preview = plan.preview();
    let mut n = 100;
    let mut ids = || {
        n += 1;
        record_id(n)
    };
    assert_eq!(plan.apply(Actor::Agent, &preview, &mut ids, now()), Err(PmemError::HumanOnly));
    let other = TransferPlan::new(a.clone(), b.clone(), records[..1].to_vec()).unwrap();
    assert_eq!(other.apply(Actor::User, &preview, &mut ids, now()), Err(PmemError::PreviewChanged));
    assert_eq!(plan.apply(Actor::User, &preview, || record_id(1), now()), Err(PmemError::Invalid("record id")));
    let copies = plan.apply(Actor::User, &preview, &mut ids, now()).unwrap();
    assert_eq!(copies.len(), 2);
    for (copy, source) in copies.iter().zip(&records) {
        assert_ne!(copy.record_id, source.record_id);
        assert_eq!((&copy.project_uuid, copy.state), (b.project(), RecordState::Generated));
        assert_eq!(copy.body.provenance, source.body.provenance);
    }
}

#[test]
fn an_import_is_all_or_nothing_and_only_into_the_same_project() {
    let (a, b) = (ctx(P1, S1), ctx(P2, S2));
    let good = vec![record(&a, 1)];
    assert_eq!(check_import(&a, Actor::User, &project(P1), &good), Ok(()));
    assert_eq!(check_import(&a, Actor::Agent, &project(P1), &good), Err(PmemError::HumanOnly));
    assert_eq!(check_import(&b, Actor::User, &project(P1), &good), Err(PmemError::ForeignSpace));
    let mixed = vec![record(&a, 1), record(&b, 2)];
    assert_eq!(check_import(&a, Actor::User, &project(P1), &mixed), Err(PmemError::CrossSpace));
    let mut forged = record(&a, 1);
    forged.body.knowledge = KnowledgeType::VerifiedFact;
    assert_eq!(check_import(&a, Actor::User, &project(P1), &[forged]), Err(PmemError::UnprovenFact));
}

#[test]
fn hostile_sizes_are_refused() {
    let a = ctx(P1, S1);
    let mut big = new_record(KnowledgeType::SourceData);
    big.content = "x".repeat(cfa4_pmem::record::MAX_CONTENT + 1);
    assert_eq!(big.into_record(&a, record_id(1), now()), Err(PmemError::Invalid("content")));
    let mut unsure = new_record(KnowledgeType::Inference);
    unsure.provenance.confidence_milli = Some(1001);
    assert_eq!(unsure.check(), Err(PmemError::Invalid("confidence")));
}
