//! FS-30: real CLI process, real worker startup count; worker output is a test double.
#[cfg(unix)]
mod unix {
    use serde_json::{Value, json};
    use std::{
        fs,
        io::Write,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        process::{Command, Stdio},
        time::{SystemTime, UNIX_EPOCH},
    };
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn run(args: &[&str], lines: &[Value]) -> (Vec<Value>, Option<Value>) {
        let mut p = Command::new(env!("CARGO_BIN_EXE_scene-stream"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            let mut input = p.stdin.take().unwrap();
            for line in lines {
                writeln!(input, "{line}").unwrap();
            }
        }
        let out = p.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let rows = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        let report = String::from_utf8(out.stderr)
            .unwrap()
            .lines()
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            .find(|v| v["event"] == "phase_profile");
        (rows, report)
    }
    #[test]
    fn profiled_runtime_preserves_contract_and_only_ambiguity_starts_worker() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = Temp(
            std::env::temp_dir().join(format!("scene-profile-{}-{nonce}", std::process::id())),
        );
        fs::create_dir(&dir.0).unwrap();
        let db = dir.0.join("lexicon.db");
        scene_stream::semantic::seed(db.to_str().unwrap()).unwrap();
        let worker = dir.0.join("worker.sh");
        let marker = dir.0.join("started");
        fs::write(&worker,format!("#!/bin/sh\nprintf 'start\\n' >> '{}'\nwhile IFS= read -r line; do printf '{{\"index\":0}}\\n'; done\n",marker.display())).unwrap();
        fs::set_permissions(&worker, fs::Permissions::from_mode(0o700)).unwrap();
        let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("config/runtime.json");
        let args = [
            "runtime",
            config.to_str().unwrap(),
            "--lexicon",
            db.to_str().unwrap(),
            "--intent-model",
            worker.to_str().unwrap(),
            "--profile",
        ];
        let fixed = vec![
            json!({"stream":"30064771072 30064771073,0,1,0,0,0,10,10"}),
            json!({"id":1,"text":"화면 상태 알려줘"}),
            json!({"id":2,"text":"open youtube in browser"}),
            json!({"id":3,"text":"unregistered"}),
            json!({"id":4,"text":"invalid\ntext"}),
            json!({"id":5,"state":"no_speech"}),
        ];
        let (rows, report) = run(&args, &fixed);
        assert!(
            !marker.exists(),
            "certain/denied/missing input must not launch model"
        );
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0]["changed"], 1);
        assert_eq!(rows[1]["state"], "verified");
        assert_eq!(rows[1]["detail"]["nodes"], 1);
        for (i, state) in [
            (2, "unbound"),
            (3, "missing"),
            (4, "conflict"),
            (5, "no_speech"),
        ] {
            assert_eq!(rows[i]["state"], state);
        }
        assert!(rows[1..].iter().all(|r| r["model_calls"] == 0));
        let p = &report.unwrap()["runtime"];
        assert_eq!(p["frame_service"]["count"], 1);
        assert_eq!(p["stages"]["deterministic_intent"]["count"], 4);
        assert_eq!(p["stages"]["uncertain_model"]["count"], 0);
        assert_eq!(p["stages"]["execution"]["count"], 1);
        assert_eq!(p["routes"]["no_speech"], 1);
        let mut mixed = fixed.clone();
        mixed.push(json!({"id":6,"text":"open youtube"}));
        mixed.push(json!({"id":7,"text":"open youtube"}));
        let (mut prof, report) = run(&args, &mixed);
        assert_eq!(fs::read_to_string(&marker).unwrap(), "start\n");
        for v in &prof[6..] {
            assert_eq!(v["state"], "ambiguous");
            assert_eq!(v["model_calls"], 1);
            assert!(v.get("request").is_none());
            assert_eq!(v["advice"]["state"], "suggested");
        }
        let p = &report.unwrap()["runtime"];
        assert_eq!(p["advisory_attempts"], 2);
        assert_eq!(p["stages"]["uncertain_model"]["count"], 2);
        assert_eq!(p["stages"]["execution"]["count"], 1);
        let (mut normal, report) = run(&args[..args.len() - 1], &mixed);
        assert!(report.is_none());
        for r in prof.iter_mut().chain(normal.iter_mut()) {
            if let Some(obj) = r.as_object_mut() {
                obj.remove("runtime_elapsed_us");
            }
        }
        assert_eq!(prof, normal);
    }
}
