//! The `broadcast-ebu-r128` profile judges programme loudness and true peak by EBU R 128, checked
//! at the bounds the owner approved (2026-11-28).

use cfa4_qc::profile::{QcProfile, Requirement};
use cfa4_qc::report::{Status, evaluate};

#[test]
fn loudness_is_judged_around_minus_23_lufs() {
    let p = QcProfile::builtin("broadcast-ebu-r128").unwrap();
    let spec = &p.checks["audio.loudness"];
    for (lufs_value, want) in
        [(-23.0, Status::Pass), (-22.6, Status::Pass), (-23.8, Status::Warn), (-22.2, Status::Warn), (-25.0, Status::Fail), (-16.0, Status::Fail)]
    {
        assert_eq!(evaluate(spec, lufs_value), want, "{lufs_value} LUFS");
    }
}

#[test]
fn true_peak_above_minus_1_dbtp_fails_and_there_is_no_warning_band() {
    let p = QcProfile::builtin("broadcast-ebu-r128").unwrap();
    let spec = &p.checks["audio.truePeak"];
    assert_eq!(evaluate(spec, -1.5), Status::Pass);
    assert_eq!(evaluate(spec, -1.0), Status::Pass);
    assert_eq!(evaluate(spec, -0.5), Status::Fail);
    assert_eq!(evaluate(&p.checks["audio.clipping"], 1.0), Status::Fail);
}

#[test]
fn mandatory_checks_and_human_review() {
    let p = QcProfile::builtin("broadcast-ebu-r128").unwrap();
    assert_eq!(p.version, 1);
    assert_eq!(p.human_review, Requirement::Mandatory);
    for id in ["integrity.decode", "integrity.frameCount", "audio.loudness", "audio.truePeak"] {
        assert!(p.mandatory().any(|m| m == id), "{id}");
    }
    assert_eq!(p.checks["audio.loudnessRange"].requirement, Requirement::Optional);
}
