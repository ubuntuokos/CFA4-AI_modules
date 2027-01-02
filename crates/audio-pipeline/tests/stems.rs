//! Contract of stem separation and dereverb (master plan 18, S1).

use cfa4_ai_jobs::FailureKind;
use cfa4_audio_pipeline::{
    AudioStemKind, CAPABILITY_DEREVERB, CAPABILITY_SEPARATE, StemDevice, StemError, StemInput, StemModel, StemModelFile, StemModelPackage, StemOperation,
    StemOutput, StemProfile, StemQuality, StemRequest, StemResponse, StemSeparatorFile, WEIGHTS_REVISION,
};
use cfa4_audiocpp_adapter::HardwareSnapshot;
use chrono::{TimeZone, Utc};

const H: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const GIB: u64 = 1024 * 1024 * 1024;

fn file(path: &str) -> StemModelFile {
    StemModelFile { path: path.into(), sha256: H.into() }
}

fn request(channels: u16) -> StemRequest {
    StemRequest {
        job_id: "job-1".into(),
        operation: StemOperation::Separate,
        profile: StemProfile::Balanced,
        quality: StemQuality::High,
        device: StemDevice::Cuda(0),
        package: StemModelPackage {
            model: StemModel::V1Large,
            encoder: file("/models/encoder.safetensors"),
            separators: StemModel::V1Large
                .separator_stems()
                .iter()
                .map(|s| StemSeparatorFile { path: format!("/models/{}.safetensors", s[0].token()), sha256: H.into(), stems: s.to_vec() })
                .collect(),
        },
        license_accepted: true,
        input: StemInput { file: "input.f32".into(), sha256: H.into(), source_sha256: H.into(), sample_rate: 48_000, channels, frames: 480_000 },
        stems: vec![AudioStemKind::Vocals, AudioStemKind::Other],
    }
}

fn response(req: &StemRequest) -> StemResponse {
    StemResponse {
        job_id: req.job_id.clone(),
        device: req.device,
        runtime_version: "torch-2.14.1".into(),
        outputs: req
            .stems
            .iter()
            .map(|s| StemOutput {
                stem: *s,
                file: format!("{}.f32", s.token()),
                sha256: H.into(),
                frames: req.input.frames,
                sample_rate: req.input.sample_rate,
                channels: req.input.channels,
            })
            .collect(),
    }
}

#[test]
fn profiles_and_capabilities_follow_the_plan() {
    assert_eq!(StemProfile::default().defaults(), (StemModel::V1Large, StemQuality::High));
    assert_eq!(StemProfile::Quality.defaults(), (StemModel::V1Large, StemQuality::Highest));
    assert_eq!(StemProfile::Fast.defaults(), (StemModel::V1Small, StemQuality::Medium));
    assert_eq!(StemProfile::Dereverb.defaults().0.operation(), StemOperation::Dereverb);
    assert_eq!(StemOperation::Separate.capability(), CAPABILITY_SEPARATE);
    assert_eq!(StemOperation::Dereverb.capability(), CAPABILITY_DEREVERB);
    assert_eq!(StemModel::V1Large.residual(), Some(AudioStemKind::Other));
    assert_eq!(StemModel::V1Small.residual(), None);
}

#[test]
fn the_request_round_trips_and_refuses_unknown_fields() {
    let req = request(2);
    req.validate().unwrap();
    let mut value = serde_json::to_value(&req).unwrap();
    assert_eq!(value["device"], "cuda:0");
    assert_eq!(value["package"]["model"], "stem-fission-v1-large");
    assert_eq!(value["licenseAccepted"], true);
    assert_eq!(serde_json::from_value::<StemRequest>(value.clone()).unwrap(), req);
    value["surprise"] = 1.into();
    assert!(serde_json::from_value::<StemRequest>(value.clone()).is_err());
    value.as_object_mut().unwrap().remove("surprise");
    for bad in ["auto", "cuda", "cuda:", "cuda:100", "cuda:+1"] {
        value["device"] = bad.into();
        assert!(serde_json::from_value::<StemRequest>(value.clone()).is_err(), "{bad}");
    }
}

#[test]
fn hostile_requests_are_errors() {
    for channels in [0, 3, 6] {
        assert_eq!(request(channels).validate(), Err(StemError::UnsupportedChannels(channels)));
    }
    let mut r = request(2);
    r.license_accepted = false;
    assert_eq!(r.validate(), Err(StemError::LicenseMissing));
    let mut r = request(2);
    r.input.frames = u64::MAX;
    assert_eq!(r.validate(), Err(StemError::InputTooLarge));
    assert!(r.timeout_seconds() > 600);
    let mut r = request(2);
    r.input.sample_rate = 0;
    assert!(r.validate().is_err());
    for name in ["", "../x", "/etc/passwd", "a/b", ".hidden"] {
        let mut r = request(2);
        r.input.file = name.into();
        assert!(r.validate().is_err(), "{name}");
    }
    let mut r = request(2);
    r.stems = vec![AudioStemKind::Vocals, AudioStemKind::Vocals];
    assert!(r.validate().is_err());
    r.stems = vec![AudioStemKind::Reverb];
    assert!(r.validate().is_err());
    r.stems = Vec::new();
    assert!(r.validate().is_err());
    let mut r = request(2);
    r.operation = StemOperation::Dereverb;
    assert!(r.validate().is_err());
    let mut r = request(2);
    r.package.encoder.path = String::new();
    assert!(matches!(r.validate(), Err(StemError::ModelMissing(_))));
    let mut r = request(2);
    r.package.separators.swap(1, 2);
    assert!(r.validate().is_err());
}

#[test]
fn a_job_is_refused_below_the_floor_or_without_disk_space() {
    let r = request(2);
    assert_eq!(r.output_bytes().unwrap(), 480_000 * 2 * 4 * 2);
    // 10 s at 44.1 kHz plus two chunks; the mixture and three computed stems, then the weights.
    assert_eq!(r.scratch_bytes().unwrap(), (441_000 + 2 * 352_800) * (4 * 8 + 4));
    let need = r.output_bytes().unwrap() + r.scratch_bytes().unwrap();
    let big = HardwareSnapshot { ram_bytes: 64 * GIB, vram_bytes: Some(16 * GIB) };
    r.admit(big, need).unwrap();
    assert_eq!(r.admit(big, need - 1), Err(StemError::DiskSpace { need, free: need - 1 }));
    let small = HardwareSnapshot { ram_bytes: 64 * GIB, vram_bytes: Some(8 * GIB) };
    assert!(matches!(r.admit(small, need), Err(StemError::OutOfMemory(_))));
}

#[test]
fn only_a_complete_result_is_accepted() {
    for channels in [1, 2] {
        let req = request(channels);
        let good = response(&req);
        good.validate(&req).unwrap();
        let row = good.provenance(&req, Utc.timestamp_opt(1_800_000_000, 0).unwrap()).unwrap();
        assert_eq!(row.model_version, WEIGHTS_REVISION);
        assert_eq!(row.channels, channels);
        assert_eq!(row.params_json["mono_downmix"], channels == 1);
        assert_eq!(row.params_json["capability"], CAPABILITY_SEPARATE);
        assert!(row.params_json.get("confidence").is_none());

        let mut partial = good.clone();
        partial.outputs.pop();
        assert!(partial.validate(&req).is_err());
        let mut short = good.clone();
        short.outputs[0].frames -= 1;
        assert!(short.validate(&req).is_err());
        let mut twice = good.clone();
        twice.outputs[1] = twice.outputs[0].clone();
        assert!(twice.validate(&req).is_err());
        let mut overwrite = good.clone();
        overwrite.outputs[0].file = req.input.file.clone();
        assert!(overwrite.validate(&req).is_err());
        let mut moved = good.clone();
        moved.device = StemDevice::Cpu;
        assert!(moved.validate(&req).is_err());
    }
}

#[test]
fn errors_map_to_job_failure_kinds() {
    assert_eq!(StemError::Cancelled.failure_kind(), None);
    assert_eq!(StemError::Timeout.failure_kind(), Some(FailureKind::Timeout));
    assert_eq!(StemError::LicenseMissing.failure_kind(), Some(FailureKind::LicenseMissing));
    assert_eq!(StemError::UnsupportedChannels(6).failure_kind(), Some(FailureKind::InvalidRequest));
    assert_eq!(StemError::ModelIntegrity("x".into()).failure_kind(), Some(FailureKind::ModelIntegrity));
    let r = request(2);
    let mut cpu = r.clone();
    cpu.device = StemDevice::Cpu;
    assert!(cpu.timeout_seconds() > r.timeout_seconds());
    assert!(cpu.cancel_grace_seconds() > r.cancel_grace_seconds());
}
