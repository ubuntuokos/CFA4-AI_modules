use std::path::PathBuf;

use super::*;

fn ctx() -> Context {
    Context {
        project_dirs: vec![PathBuf::from("/work/film")],
        media: vec![PathBuf::from("/media/rushes")],
        media_file: Some(PathBuf::from("/media/rushes/a.mov")),
        cache_dir: Some(PathBuf::from("/home/u/.cache/cfa4")),
        config_dir: Some(PathBuf::from("/home/u/.config/cfa4")),
        export_targets: vec![PathBuf::from("/work/out/film.mp4")],
        app_dirs: vec![PathBuf::from("/opt/cfa4")],
        helper_exes: vec![PathBuf::from("/opt/cfa4/bin/cfa4-media-host")],
        loopback_ports: vec![9876],
        download_target: Some(PathBuf::from("/home/u/.cache/cfa4/models")),
        model_source: Some(PathBuf::from("/tmp/m.ckpt")),
        model_output: Some(PathBuf::from("/tmp/m.safetensors")),
        ..Context::default()
    }
}

fn full_support() -> Support {
    Support { landlock_abi: 8, seccomp: true, apparmor: true, userns_restricted: true, ..Support::default() }
}

#[test]
fn profiles_follow_plan_table() {
    let c = ctx();
    let p = |k| Profile::for_process(k, &c);

    // media host: only the opened file, writes nothing, no network, starts nothing (D2)
    let m = p(ProcessKind::MediaHost);
    assert_eq!(m.read, vec![PathBuf::from("/opt/cfa4"), PathBuf::from("/media/rushes/a.mov")]);
    assert!(m.write.is_empty() && m.exec.is_empty());
    assert_eq!(m.network, Network::None);
    assert!(!m.covers(&PathBuf::from("/media/rushes/b.mov")), "only the one file");

    // engine: loopback only, its own helpers, writes project/cache/export (D5)
    let e = p(ProcessKind::Engine);
    assert_eq!(e.network, Network::Loopback { ports: vec![9876] });
    assert_eq!(e.exec, c.helper_exes);
    assert!(e.write.contains(&PathBuf::from("/work/film")));
    // the export is a single output file, never its directory
    assert_eq!(e.outputs, vec![PathBuf::from("/work/out/film.mp4")]);
    assert!(!e.write.contains(&PathBuf::from("/work/out")));
    assert!(e.read.contains(&PathBuf::from("/media/rushes")));

    // downloader: reads nothing of the user's, writes only the target, HTTPS out (D5)
    let f = p(ProcessKind::Fetch);
    assert_eq!(f.read, vec![PathBuf::from("/opt/cfa4")]);
    assert_eq!(f.write, vec![PathBuf::from("/home/u/.cache/cfa4/models")]);
    assert_eq!(f.network, Network::Outbound { ports: vec![443] });
    assert!(f.exec.is_empty());
    // a certificate bundle named by SSL_CERT_FILE is read, nothing else is added
    let roots = Context { tls_roots: vec![PathBuf::from("/home/u/ca.pem")], ..c.clone() };
    let fr = Profile::for_process(ProcessKind::Fetch, &roots);
    assert_eq!(fr.read, vec![PathBuf::from("/opt/cfa4"), PathBuf::from("/home/u/ca.pem")]);
    assert!(Profile::for_process(ProcessKind::Engine, &roots).read.iter().all(|r| r != &PathBuf::from("/home/u/ca.pem")));

    // plug-ins and the model converter: no network, no program start (D7)
    for k in [ProcessKind::PluginHost, ProcessKind::ModelConverter] {
        assert_eq!(p(k).network, Network::None, "{k:?}");
        assert!(p(k).exec.is_empty(), "{k:?}");
    }
    let mc = p(ProcessKind::ModelConverter);
    assert!(mc.write.is_empty());
    assert_eq!(mc.outputs, vec![PathBuf::from("/tmp/m.safetensors")]);
    assert!(mc.covers(&PathBuf::from("/tmp/m.safetensors")) && !mc.covers(&PathBuf::from("/tmp/other")), "only the output file");
    assert!(p(ProcessKind::PluginHost).write.is_empty());

    // LLM engine: one model file, its own directory, no network
    let c3 = Context { runtime_dir: Some(PathBuf::from("/run/user/1000/llm")), model_source: Some(PathBuf::from("/models/m.gguf")), ..c.clone() };
    let llm = Profile::for_process(ProcessKind::LlmEngine, &c3);
    assert_eq!(llm.network, Network::None);
    assert!(!llm.gpu && llm.outputs.is_empty() && llm.devices.is_empty());
    assert_eq!(llm.read, vec![PathBuf::from("/opt/cfa4"), PathBuf::from("/models/m.gguf")]);
    assert_eq!(llm.write, vec![PathBuf::from("/run/user/1000/llm")]);
    assert!(!llm.covers(&PathBuf::from("/work/film/a.fcproj")), "no project access");
    // CUDA: the same engine profile with the GPU device nodes; network stays off
    let llm_gpu = Profile::for_process(ProcessKind::LlmEngine, &Context { gpu: true, ..c3.clone() });
    assert!(llm_gpu.gpu, "the CUDA engine needs the GPU device nodes");
    assert_eq!(llm_gpu.network, Network::None);
    assert_eq!(llm_gpu.read, llm.read);
    assert_eq!(llm_gpu.write, llm.write);

    // reconstruction engine: one dataset, its own folder, only the named card, no network
    let c4 = Context { gpu_devices: vec![PathBuf::from("/dev/nvidia1")], helper_exes: vec![PathBuf::from("/opt/brush_app")], app_dirs: vec![], ..c3.clone() };
    let recon = Profile::for_process(ProcessKind::ReconEngine, &c4);
    assert_eq!((&recon.network, recon.gpu, recon.outputs.len()), (&Network::None, false, 0));
    assert_eq!(recon.write, vec![PathBuf::from("/run/user/1000/llm")]);
    assert_eq!(recon.exec, vec![PathBuf::from("/opt/brush_app")]);
    assert!(recon.covers(&PathBuf::from("/dev/nvidia1")) && recon.covers(&PathBuf::from("/dev/nvidiactl")));
    assert!(!recon.covers(&PathBuf::from("/dev/nvidia0")) && !recon.covers(&PathBuf::from("/dev/dri/renderD128")), "another card stays closed");
    assert!(!recon.covers(&PathBuf::from("/work/film/a.fcproj")), "no project access");

    // agent host (AI job tools): no network, no program start, reads the project, writes cache and
    // runtime only (D5)
    let c2 = Context { runtime_dir: Some(PathBuf::from("/run/user/1000")), font_dirs: vec![PathBuf::from("/home/u/.fonts")], ..c.clone() };
    let ah = Profile::for_process(ProcessKind::AgentHost, &c2);
    assert_eq!(ah.network, Network::None);
    assert!(ah.exec.is_empty() && ah.outputs.is_empty() && ah.devices.is_empty() && !ah.gpu);
    assert_eq!(ah.read, vec![PathBuf::from("/opt/cfa4"), PathBuf::from("/work/film"), PathBuf::from("/media/rushes"), PathBuf::from("/home/u/.fonts")]);
    assert_eq!(ah.write, vec![PathBuf::from("/home/u/.cache/cfa4"), PathBuf::from("/run/user/1000")]);
    assert!(ah.covers(&PathBuf::from("/work/film/a.fcproj")) && !ah.write.contains(&PathBuf::from("/work/film")), "the project is read-only");
    assert_eq!(ProcessKind::AgentHost.id(), "agentHost");
    assert_eq!(ProcessKind::AgentHost.label(), "Agent host (AI job tools)");

    // only the studio host goes out to the network
    for k in ProcessKind::ALL {
        let any = p(k).network == Network::Any;
        assert_eq!(any, matches!(k, ProcessKind::StudioHost | ProcessKind::BrowserSource), "{k:?}");
    }
}

#[test]
fn io_host_gets_devices_and_one_directory_and_nothing_else() {
    let c = Context {
        capture_devices: vec![PathBuf::from("/dev/blackmagic/io0")],
        recording_dir: Some(PathBuf::from("/home/u/.local/share/cfa4/files/staging")),
        // everything else a context can name must not reach the I/O host
        project_dirs: vec![PathBuf::from("/work/film")],
        media: vec![PathBuf::from("/media/rushes")],
        export_targets: vec![PathBuf::from("/work/out/film.mp4")],
        helper_exes: vec![PathBuf::from("/opt/cfa4/bin/helper")],
        loopback_ports: vec![9876],
        runtime_dir: Some(PathBuf::from("/run/user/1000")),
        ..ctx()
    };
    let p = Profile::for_process(ProcessKind::IoHost, &c);
    assert_eq!(p.devices, vec![PathBuf::from("/dev/blackmagic/io0")]);
    assert_eq!(p.write, vec![PathBuf::from("/home/u/.local/share/cfa4/files/staging")]);
    assert_eq!(p.read, vec![PathBuf::from("/opt/cfa4")], "only the program files, the system read paths come on top");
    assert!(p.outputs.is_empty() && p.exec.is_empty(), "no single files, no program start");
    assert_eq!(p.network, Network::None, "no network");
    assert!(!p.gpu, "no GPU");
    assert!(p.covers(&PathBuf::from("/dev/blackmagic/io0")) && !p.covers(&PathBuf::from("/dev/blackmagic/io1")), "only the named node");
    assert!(!p.covers(&PathBuf::from("/home/u/.ssh/id_ed25519")) && !p.covers(&PathBuf::from("/home/u")), "never $HOME");
    assert_eq!(ProcessKind::IoHost.id(), "ioHost");
    assert_eq!(ProcessKind::IoHost.label(), "Capture and playout host");
    // the no-network seccomp filter applies, including the program-start ban
    #[cfg(target_os = "linux")]
    assert!(linux::seccomp_program(&p).unwrap().len() > linux::seccomp_program(&Profile::for_process(ProcessKind::StudioHost, &c)).unwrap().len());
    // an empty context grants nothing, and it can start wherever a media host can
    let bare = Profile::for_process(ProcessKind::IoHost, &Context::default());
    assert!(bare.devices.is_empty() && bare.write.is_empty());
    assert_eq!(missing(&p, &full_support()), Vec::<String>::new());
}

#[test]
fn no_profile_reads_home_by_default() {
    let empty = Context::default();
    for k in ProcessKind::ALL {
        let p = Profile::for_process(k, &empty);
        assert!(p.read.is_empty() && p.write.is_empty() && p.outputs.is_empty() && p.exec.is_empty() && p.devices.is_empty(), "{k:?}: {p:?}");
    }
    for s in profile::SYSTEM_READ {
        assert!(!s.starts_with("/home") && !s.starts_with("/root") && *s != "/proc", "{s}");
    }
}

#[test]
fn kind_ids_round_trip() {
    for k in ProcessKind::ALL {
        assert_eq!(ProcessKind::from_id(k.id()), Some(k));
        assert_eq!(serde_json::to_value(k).unwrap(), serde_json::json!(k.id()));
    }
    assert_eq!(ProcessKind::from_id("nope"), None);
}

#[test]
fn strict_mode_names_what_is_missing() {
    let c = ctx();
    let engine = Profile::for_process(ProcessKind::Engine, &c);
    assert!(missing(&engine, &full_support()).is_empty());

    let none = Support::default();
    let m = missing(&engine, &none);
    assert_eq!(m.len(), 3, "{m:?}");
    assert!(m.iter().any(|s| s.contains("seccomp")));

    // ABI 1 and 2 leave truncation unchecked: strict mode needs ABI 3 for every profile
    for abi in [1, 2] {
        let early = Support { landlock_abi: abi, seccomp: true, ..Support::default() };
        let m = missing(&Profile::for_process(ProcessKind::StudioHost, &c), &early);
        assert_eq!(m, vec!["Landlock ABI 3 (file truncation rules)".to_string()], "ABI {abi}");
    }

    // ABI 3: file rules but no port rules; port-limited profiles miss them, unrestricted ones don't
    let old = Support { landlock_abi: 3, seccomp: true, ..Support::default() };
    assert_eq!(missing(&engine, &old), vec!["Landlock ABI 4 (network port rules)".to_string()]);
    assert!(missing(&Profile::for_process(ProcessKind::StudioHost, &c), &old).is_empty());

    // the browser source needs AppArmor for Chromium's sandbox (AppImage has none: D4, VIII)
    let browser = Profile::for_process(ProcessKind::BrowserSource, &c);
    assert!(missing(&browser, &full_support()).is_empty());
    assert_eq!(missing(&browser, &Support { apparmor: false, ..full_support() }).len(), 1);
}

#[test]
fn browser_source_is_not_applied_here() {
    let p = Profile::for_process(ProcessKind::BrowserSource, &Context::default());
    assert!(matches!(apply(&p, Mode::Strict), Err(SandboxError::External("browserSource"))));
}

#[test]
fn status_lists_every_process_kind() {
    let v = status(&ctx());
    let procs = v["processes"].as_array().unwrap();
    assert_eq!(procs.len(), ProcessKind::ALL.len());
    for p in procs {
        for k in ["kind", "label", "read", "write", "outputs", "exec", "network", "devices", "gpu", "canStart", "missing"] {
            assert!(!p[k].is_null(), "{k} in {p}");
        }
    }
    assert!(v["support"]["landlockAbi"].is_u64());
    assert!(v["support"]["seccomp"].is_boolean());
    assert!(v["self"]["seccompMode"].is_u64());
    assert_eq!(v["unsupported"], false);
}

#[cfg(target_os = "linux")]
#[test]
fn seccomp_programs_build_for_every_kind() {
    let c = ctx();
    for k in ProcessKind::ALL {
        let prog = linux::seccomp_program(&Profile::for_process(k, &c)).unwrap();
        assert!(!prog.is_empty(), "{k:?}");
    }
    // the no-network filter is longer (socket family checks)
    let none = linux::seccomp_program(&Profile::for_process(ProcessKind::MediaHost, &c)).unwrap();
    let any = linux::seccomp_program(&Profile::for_process(ProcessKind::StudioHost, &c)).unwrap();
    assert!(none.len() > any.len());
}

/// The `socket` rules per network: no network refuses IP and packet sockets outright; loopback
/// also loses UDP and raw sockets (Landlock restricts TCP ports only); outbound keeps UDP for DNS.
#[cfg(target_os = "linux")]
#[test]
fn socket_rules_follow_the_network() {
    let n = |network: Network| linux::socket_rules_len(&network);
    assert_eq!(n(Network::None), 3);
    assert_eq!(n(Network::Loopback { ports: vec![9876] }), 1 + 2 * 2, "packet + IPv4/IPv6 x datagram/raw");
    assert_eq!(n(Network::Outbound { ports: vec![443] }), 1 + 2, "packet + IPv4/IPv6 raw");
    assert_eq!(n(Network::Any), 0);
}

#[test]
fn the_provider_host_gets_its_ports_and_its_socket_directory_only() {
    let ctx =
        Context { runtime_dir: Some("/run/cfa4-provider".into()), loopback_ports: vec![11434], project_dirs: vec!["/home/u/p".into()], ..Context::default() };
    let p = Profile::for_process(ProcessKind::ProviderHost, &ctx);
    assert_eq!(p.network, Network::Loopback { ports: vec![11434] });
    assert_eq!(p.write, vec![std::path::PathBuf::from("/run/cfa4-provider")]);
    assert!(p.read.is_empty() && p.outputs.is_empty() && p.exec.is_empty() && p.devices.is_empty() && !p.gpu);
}

#[test]
fn the_skill_scanner_reads_one_skill_writes_its_work_folder_and_has_no_network() {
    let ctx = Context {
        model_source: Some("/home/u/.local/share/cfa4/skills/abc/source".into()),
        runtime_dir: Some("/tmp/skillqa-scan-x".into()),
        helper_exes: vec!["/home/u/.local/share/cfa4/tools/skillspector/2.13.7/venv/bin/skillspector".into()],
        project_dirs: vec!["/home/u/p".into()],
        media: vec!["/media/rushes".into()],
        ..Context::default()
    };
    let p = Profile::for_process(ProcessKind::SkillScanner, &ctx);
    assert_eq!(p.network, Network::None);
    assert_eq!(p.read, vec![std::path::PathBuf::from("/home/u/.local/share/cfa4/skills/abc/source")]);
    assert_eq!(p.write, vec![std::path::PathBuf::from("/tmp/skillqa-scan-x")]);
    assert_eq!(p.exec, ctx.helper_exes);
    assert!(!p.covers(std::path::Path::new("/home/u/p")) && !p.covers(std::path::Path::new("/media/rushes")), "no project, no media");
    assert!(p.outputs.is_empty() && p.devices.is_empty() && !p.gpu);
    assert_eq!(ProcessKind::from_id("skillScanner"), Some(ProcessKind::SkillScanner));
}
