use scene_stream::{Adapter, Node, Scene, ScopeUpdate};
use std::{
    io::{self, BufRead, Read},
    time::Instant,
};

struct LineAdapter<R>(R);
impl<R: BufRead> Adapter for LineAdapter<R> {
    type Error = String;
    fn next_scope(&mut self) -> Result<Option<ScopeUpdate>, String> {
        let mut line = String::new();
        if self.0.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Ok(None);
        }
        scene_stream::runtime::parse_scope_line(&line).map(Some)
    }
}
fn main() -> Result<(), String> {
    if std::env::args().nth(1).as_deref() == Some("generate") {
        return scene_stream::generation::cli(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("assist") {
        return scene_stream::assist::cli(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("foreground-watch") {
        let args: Vec<_> = std::env::args().skip(2).collect();
        let [samples, interval] = args.as_slice() else {
            return Err("foreground-watch SAMPLES INTERVAL_MS".into());
        };
        return scene_stream::foreground::watch(
            samples.parse().map_err(|_| "samples")?,
            interval.parse().map_err(|_| "interval")?,
        );
    }
    if std::env::args().nth(1).as_deref() == Some("context-profile") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        if let [path, op, domain] = args.as_slice()
            && matches!(op.as_str(), "list" | "history")
        {
            println!(
                "{}",
                scene_stream::context::query_profile(path, domain, op == "history")?
            );
            return Ok(());
        }
        return scene_stream::context::register(&args);
    }
    if std::env::args().nth(1).as_deref() == Some("contextual") {
        let args: Vec<String> = std::env::args().collect();
        if args.len() < 4 {
            return Err("contextual DICTIONARY PROFILE [--decision-model WORKER] [--judgment-profile FRAME] [--channels INVENTORY] [--mission on] [--mission-model WORKER] [--workspace ROOT] [--inventory on] [--constraints on]".into());
        }
        let mut advisor = None;
        let mut judgment = None;
        let mut channels = None;
        let mut mission_on = false;
        let mut mission_worker = None;
        let mut queue_db = None;
        let mut generation = false;
        let mut generation_slot: Option<Vec<String>> = None;
        let mut workspace = None;
        let mut inventory = false;
        let mut constraints = false;
        for pair in args[4..].chunks(2) {
            let [key, value] = pair else {
                return Err("missing option value".into());
            };
            match key.as_str() {
                "--decision-model" if advisor.is_none() => {
                    advisor = Some(scene_stream::advice::Advisor::axes(value.clone()))
                }
                "--channels" if channels.is_none() => {
                    channels = Some(scene_stream::channel::Channels::load(value)?)
                }
                "--judgment-profile" if judgment.is_none() => {
                    judgment = Some(scene_stream::judgment::Profile::load(value)?)
                }
                "--constraints" if !constraints && value == "on" => constraints = true,
                "--inventory" if !inventory && value == "on" => inventory = true,
                "--workspace" if workspace.is_none() => workspace = Some(value.clone()),
                "--mission" if !mission_on && value == "on" => mission_on = true,
                "--queue-db" if queue_db.is_none() => queue_db = Some(value.clone()),
                "--generation" if !generation && value == "on" => generation = true,
                "--generation-slot-worker" if generation_slot.is_none() => {
                    let argv: Vec<String> = serde_json::from_str(value)
                        .map_err(|_| "invalid generation slot worker argv")?;
                    if !(1..=8).contains(&argv.len())
                        || !std::path::Path::new(&argv[0]).is_absolute()
                        || argv
                            .iter()
                            .any(|s| s.is_empty() || s.len() > 2048 || s.contains('\0'))
                    {
                        return Err("invalid generation slot worker argv".into());
                    }
                    generation_slot = Some(argv);
                }
                "--mission-model" if mission_worker.is_none() => {
                    mission_worker = Some(value.clone())
                }
                _ => return Err("invalid contextual option".into()),
            }
        }
        let router = scene_stream::semantic::router(&args[2])?;
        let router = if let Some(channels) = channels {
            router.with_channels(channels)
        } else {
            router
        };
        let mut context = scene_stream::context::Session::open(&args[3])?;
        if inventory {
            context.enable_inventory();
        }
        if let Some(root) = workspace {
            context.approve_workspace(&root)?;
        }
        if mission_worker.is_some() && !mission_on {
            return Err("mission model requires --mission on".into());
        }
        let mut mission = mission_on.then(|| scene_stream::mission::Session::new(mission_worker));
        if let Some(path) = queue_db {
            mission
                .as_mut()
                .ok_or("queue database requires mission")?
                .enable_queue_recovery(&path)?;
        }
        if generation {
            mission
                .as_mut()
                .ok_or("generation requires mission")?
                .enable_generation();
        }
        if let Some(mut argv) = generation_slot {
            if !generation {
                return Err("generation slot worker requires generation".into());
            }
            mission
                .as_mut()
                .ok_or("generation requires mission")?
                .enable_generation_slot(argv.remove(0), argv);
        }
        if constraints {
            mission
                .as_mut()
                .ok_or("constraints require mission")?
                .enable_constraints();
        }
        let mut utterance_active = false;
        let mut stdin = io::stdin().lock();
        loop {
            let mut line = String::new();
            if stdin
                .by_ref()
                .take(16385)
                .read_line(&mut line)
                .map_err(|e| e.to_string())?
                == 0
            {
                break;
            }
            if line.len() > 16384 {
                return Err("context envelope too long".into());
            }
            let mut v: serde_json::Value =
                serde_json::from_str(&line).map_err(|e| e.to_string())?;
            if v.get("capture_token").is_some() {
                let checked = mission
                    .as_ref()
                    .ok_or_else(|| "mission disabled".to_string())
                    .and_then(|m| m.validate_voice(&mut v));
                if let Err(e) = checked {
                    println!("{}", serde_json::json!({"state":"rejected","reason":e}));
                    continue;
                }
                if let Some(result) = mission.as_mut().and_then(|m| m.process_voice_final(&mut v)) {
                    utterance_active = false;
                    context.cancel();
                    if let Some(a) = advisor.as_mut() {
                        a.invalidate();
                    }
                    println!("{result}");
                    continue;
                }
            }
            let result = if v.get("mission_event").is_some() {
                if v.as_object().is_none_or(|o| o.len() != 1) {
                    Err("mission envelope".into())
                } else {
                    mission
                        .as_mut()
                        .ok_or("mission disabled".into())
                        .and_then(|m| m.event(&v["mission_event"], utterance_active))
                }
            } else if mission.as_ref().is_some_and(|m| m.speaking())
                && (v.get("preview").is_some() || v.get("text").is_some())
            {
                Err("audio output active".into())
            } else if let Some(m) = mission.as_mut()
                && v.as_object().is_some_and(|o| o.len() == 1)
                && v["context"].as_object().is_some_and(|o| o.len() == 1)
                && v["context"]["domain"] == "design"
            {
                let clear = serde_json::json!({"context":null});
                let _ = context.event(&router, &clear, None);
                m.set_scope(Some("design"));
                utterance_active = false;
                if let Some(a) = advisor.as_mut() {
                    a.invalidate();
                }
                Ok(
                    serde_json::json!({"state":"context_bound","domain":"design","binding":null,"source":"caller_scope"}),
                )
            } else if v.get("judgment_event").is_some() {
                judgment
                    .as_mut()
                    .and_then(|p| p.event(&v))
                    .unwrap_or_else(|| Err("judgment profile required".into()))
            } else if let Some(event) = context.event(&router, &v, None) {
                if v.get("judgment_diff").is_none()
                    && v.get("selection").is_none()
                    && v.get("explore").is_none()
                    && let Some(a) = advisor.as_mut()
                {
                    a.invalidate();
                }
                event.map(|mut result| {
                    if let Some(m) = mission.as_mut() {
                        if v.get("context").is_some() {
                            utterance_active = false;
                            m.set_scope(v["context"]["domain"].as_str());
                        }
                        if v.get("cancel_preview").is_some() {
                            m.cancel_speculation();
                            utterance_active = false;
                        }
                        if let Some(preview) = v.get("preview") {
                            utterance_active = true;
                            if let (Some(id), Some(text)) =
                                (preview["id"].as_u64(), preview["text"].as_str())
                            {
                                result["mission"] = m.plan(id, text, true);
                                result["work_surface"] =
                                    scene_stream::mission::surface_summary(&result);
                            }
                        }
                    }
                    if let Some(p) = judgment.as_ref() {
                        p.apply(&mut result);
                    }
                    result
                })
            } else {
                (|| {
                    if v.as_object().is_none_or(|o| o.len() != 2) {
                        return Err("invalid final envelope".into());
                    }
                    let id = v["id"].as_u64().ok_or("id")?;
                    let text = v["text"].as_str().ok_or("text")?;
                    context.finish(id)?;
                    utterance_active = false;
                    let v = context.resolve(&router, text, id, None);
                    context.remember(&v);
                    let mut result = if let Some(m) = mission.as_mut() {
                        let mut v = v;
                        if v.get("request").is_none_or(|x| x.is_null()) && v["state"] != "conflict"
                        {
                            let plan = m.plan(id, text, false);
                            if plan["state"] == "planned" || plan.get("candidates").is_some() {
                                v["model_calls"] = serde_json::json!(
                                    v["model_calls"].as_u64().unwrap_or(0)
                                        + plan["model_calls"].as_u64().unwrap_or(0)
                                );
                                if plan["state"] != "planned" {
                                    m.clear_reference();
                                }
                                v["mission"] = plan;
                            } else {
                                v["mission"] = plan;
                                m.clear_reference();
                                if let Some(a) = advisor.as_mut() {
                                    v = a.advise(text, v);
                                }
                            }
                        } else {
                            m.clear_context();
                        }
                        v["work_surface"] = scene_stream::mission::surface_summary(&v);
                        v
                    } else if let Some(a) = advisor.as_mut() {
                        a.advise(text, v)
                    } else {
                        v
                    };
                    if let Some(p) = judgment.as_ref() {
                        p.apply_text(text, &mut result);
                    }
                    Ok(result)
                })()
            };
            println!(
                "{}",
                result.unwrap_or_else(|e| serde_json::json!({"state":"rejected","reason":e}))
            );
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("lexicon") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        return match args.as_slice() {
            [op, path] if op == "seed" => scene_stream::semantic::seed(path),
            [op, path, lang, context] if op == "glossary" => {
                println!("{}", scene_stream::semantic::glossary(path, lang, context)?);
                Ok(())
            }
            _ => Err("lexicon seed DB | lexicon glossary DB LANG CONTEXT".into()),
        };
    }
    if std::env::args().nth(1).as_deref() == Some("workflow") {
        let args: Vec<String> = std::env::args().collect();
        if args.len() != 3 {
            return Err("workflow DICTIONARY".into());
        }
        let router = scene_stream::semantic::router(&args[2])?;
        return scene_stream::work::run_workflow(&router, io::stdin().lock(), io::stdout().lock());
    }
    if matches!(
        std::env::args().nth(1).as_deref(),
        Some("intent" | "semantic")
    ) {
        let args: Vec<String> = std::env::args().collect();
        if args.len() < 3 {
            return Err(
                "intent REGISTRY [--intent-model WORKER | --decision-model WORKER] [--profile]"
                    .into(),
            );
        }
        let mut profile = false;
        let mut advisor = None;
        let mut judgment = None;
        let mut channels = None;
        let mut i = 3;
        while i < args.len() {
            match args[i].as_str() {
                "--channels" if channels.is_none() && args[1] == "semantic" => {
                    channels = Some(scene_stream::channel::Channels::load(
                        args.get(i + 1).ok_or("channel inventory")?,
                    )?);
                    i += 2;
                }
                "--profile" if !profile => {
                    profile = true;
                    i += 1;
                }
                "--judgment-profile" if judgment.is_none() => {
                    judgment = Some(scene_stream::judgment::Profile::load(
                        args.get(i + 1).ok_or("judgment profile")?,
                    )?);
                    i += 2;
                }
                "--decision-model" if advisor.is_none() => {
                    advisor = Some(scene_stream::advice::Advisor::axes(
                        args.get(i + 1).ok_or("decision worker")?.clone(),
                    ));
                    i += 2;
                }
                "--intent-model" if advisor.is_none() => {
                    advisor = Some(scene_stream::advice::Advisor::new(
                        args.get(i + 1).ok_or("model worker")?.clone(),
                    ));
                    i += 2;
                }
                _ => return Err("invalid intent option".into()),
            }
        }
        let mut meter = if profile {
            scene_stream::profile::Meter::enabled()
        } else {
            Default::default()
        };
        let router = if args[1] == "semantic" {
            scene_stream::semantic::router(&args[2])?
        } else {
            scene_stream::intent::Router::load(&args[2])?
        };
        let router = if let Some(channels) = channels {
            router.with_channels(channels)
        } else {
            router
        };
        let mut stdin = io::stdin().lock();
        let mut id = 0_u64;
        loop {
            let mut line = String::new();
            if stdin
                .by_ref()
                .take(4099)
                .read_line(&mut line)
                .map_err(|e| e.to_string())?
                == 0
            {
                break;
            }
            if line.len() > 4098 {
                return Err("intent line too long".into());
            }
            id = id.checked_add(1).ok_or("intent id overflow")?;
            let text = line.trim_end_matches(['\r', '\n']);
            let mut result =
                scene_stream::profile::route(&router, advisor.as_mut(), text, id, &mut meter);
            if let Some(p) = judgment.as_ref() {
                p.apply_text(text, &mut result);
            }
            println!("{result}");
        }
        if let Some(report) = meter.report() {
            eprintln!(
                "{}",
                serde_json::json!({"event":"phase_profile","intent":report})
            );
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("runtime") {
        return scene_stream::runtime::cli(&std::env::args().skip(2).collect::<Vec<_>>());
    }
    if std::env::args().nth(1).as_deref() == Some("commands") {
        let args: Vec<String> = std::env::args().collect();
        if args.len() < 5 {
            return Err(
                "commands REGISTRY BRIDGE PID [--read-window HWND] [--profile] [--partial-only] [MODEL_WORKER ARGS...]"
                    .into(),
            );
        }
        let registry = scene_stream::command::Registry::parse(
            &serde_json::from_str(&std::fs::read_to_string(&args[2]).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?,
        )?;
        let backend_end = if args.get(5).is_some_and(|a| a == "--read-window") {
            if !cfg!(windows)
                || args
                    .get(6)
                    .and_then(|value| value.parse::<i64>().ok())
                    .is_none_or(|handle| handle <= 0)
            {
                return Err("read-window requires a positive Windows window handle".into());
            }
            7
        } else {
            5
        };
        let backend = scene_stream::command::Worker::start(&args[3], &args[4..backend_end])?;
        let profile = args.get(backend_end).is_some_and(|a| a == "--profile");
        let first = backend_end + usize::from(profile);
        let partial_only = args.get(first).is_some_and(|a| a == "--partial-only");
        let first = first + usize::from(partial_only);
        let model = if args.len() > first {
            let mut providers: Vec<Box<dyn scene_stream::command::Decider>> = vec![];
            for provider in args[first..].split(|a| a == "--next-model") {
                if provider.is_empty() || providers.len() == 4 {
                    return Err("invalid provider list".into());
                }
                providers.push(Box::new(scene_stream::command::LazyDecider::new(
                    provider[0].clone(),
                    provider[1..].to_vec(),
                )));
            }
            Some(Box::new(scene_stream::command::Cascade::new(providers)?)
                as Box<dyn scene_stream::command::Decider>)
        } else {
            None
        };
        let mut engine = scene_stream::command::Engine::new(backend, registry, model);
        if partial_only {
            engine.enable_partial_only();
        }
        if profile {
            engine.enable_profile();
        }
        for line in io::stdin().lock().lines() {
            let line = line.map_err(|e| e.to_string())?;
            let v: serde_json::Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
            let values = v
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(&v));
            for request in values {
                if let Err(e) = engine.enqueue(request) {
                    println!(
                        "{}",
                        serde_json::json!({"id":request["id"],"state":"rejected","reason":e})
                    );
                }
            }
            while let Some(result) = engine.run_next() {
                println!("{result}");
            }
        }
        if let Some(report) = engine.profile_report() {
            eprintln!(
                "{}",
                serde_json::json!({"event":"phase_profile","command_engine":report})
            );
        }
        return Ok(());
    }
    let mut scene = Scene::new(4096);
    let mode = std::env::args().nth(1);
    if matches!(mode.as_deref(), Some("bench-diff" | "bench-full")) {
        let count = 100_000;
        let mut input: Vec<_> = (1..=1000)
            .map(|id| Node {
                id,
                parent: None,
                role: 1,
                bounds: [0; 4],
                flags: 0,
            })
            .collect();
        let mut baseline = std::collections::VecDeque::with_capacity(4096);
        for n in &input {
            scene.replace(n.id, &[*n]).unwrap();
        }
        let diff = mode.as_deref() == Some("bench-diff");
        let t = Instant::now();
        for i in 1..=count {
            input[0].bounds[0] = i;
            if diff {
                scene.replace(1, &input[..1]).unwrap();
            } else {
                if baseline.len() == 4096 {
                    baseline.pop_front();
                }
                baseline.push_back(std::hint::black_box(input.clone()));
            }
        }
        let elapsed = t.elapsed();
        if diff {
            assert_eq!(scene.nodes()[&1].bounds[0], count);
        } else {
            assert_eq!(baseline.back().unwrap()[0].bounds[0], count);
        }
        println!(
            "mode={} updates={count} ns/op={} ring_payload_bytes={}",
            mode.unwrap(),
            elapsed.as_nanos() / count as u128,
            if diff {
                scene.retained() * std::mem::size_of::<scene_stream::Event>()
            } else {
                baseline.len() * input.len() * std::mem::size_of::<Node>()
            }
        );
        return Ok(());
    }
    let args: Vec<String> = std::env::args().collect();
    if mode.as_deref() == Some("query") {
        let path = args.get(2).ok_or("query DB procedure ...")?;
        println!(
            "{}",
            scene_stream::memory::query(std::path::Path::new(path), &args[3..])?
        );
        return Ok(());
    }
    let recorder = if matches!(mode.as_deref(), Some("record" | "record-compact")) {
        let path = args
            .get(2)
            .ok_or("record DB [raw_hours]; record-compact DB [raw_hours] [row_budget]")?;
        let hours: i64 = args
            .get(3)
            .map_or(Ok(24), |s| s.parse())
            .map_err(|_| "raw_hours")?;
        if !(1..=8760).contains(&hours) {
            return Err("raw_hours must be 1..8760".into());
        }
        let path = std::path::Path::new(path);
        let r = if mode.as_deref() == Some("record-compact") {
            let budget: i64 = args
                .get(4)
                .map_or(Ok(100_000), |v| v.parse())
                .map_err(|_| "row_budget")?;
            if args.len() > 5 || !(1..=1_000_000).contains(&budget) {
                return Err("row_budget must be 1..1000000".into());
            }
            scene_stream::memory::Recorder::start_compact(path, hours * 3600000, budget)?
        } else {
            if args.len() > 4 {
                return Err("record DB [raw_hours]".into());
            }
            scene_stream::memory::Recorder::start(path, hours * 3600000)?
        };
        eprintln!("recording_session={}", r.session);
        scene.enable_capture();
        Some(r)
    } else {
        None
    };
    let fixture_pid = if mode.as_deref() == Some("verify-fixture") {
        Some(
            std::env::args()
                .nth(2)
                .ok_or("fixture PID")?
                .parse::<u64>()
                .map_err(|_| "fixture PID")?,
        )
    } else {
        None
    };
    let mut fixture_positions = std::collections::HashSet::new();
    let mut fixture_button = false;
    let mut fixture_buttons = std::collections::HashMap::<u64, u32>::new();
    let mut fixture_button_transitions = 0;
    let mut fixture_updates = 0;
    let mut adapter = LineAdapter(io::stdin().lock());
    let mut batches = 0;
    let mut deltas = 0;
    let mut times = std::collections::VecDeque::with_capacity(4096);
    let mut patches = 0;
    while let Some(ScopeUpdate {
        scope,
        nodes,
        partial,
    }) = adapter.next_scope()?
    {
        let t = Instant::now();
        let changed = if partial {
            patches += 1;
            scene.patch(scope, &nodes)
        } else {
            scene.replace(scope, &nodes)
        }
        .map_err(|e| format!("{e:?}"))?;
        deltas += changed;
        if let Some(recorder) = &recorder {
            recorder.submit(scene_stream::memory::Batch::new(
                scope,
                scene.take_captured(),
            ))?;
        }
        if fixture_pid.is_some_and(|pid| scope == (pid << 32) + 1) {
            fixture_updates += changed;
            let role = |name: &str| {
                name.bytes().fold(2166136261u32, |h, b| {
                    (h ^ u32::from(b)).wrapping_mul(16777619)
                })
            };
            for n in &nodes {
                if n.role == role("AXWindow") {
                    fixture_positions.insert(n.bounds);
                }
                if n.role == role("AXButton") && n.parent.is_some() {
                    fixture_button = true;
                    if fixture_buttons
                        .insert(n.id, n.flags)
                        .is_some_and(|old| old != n.flags)
                    {
                        fixture_button_transitions += 1;
                    }
                }
            }
        }
        if times.len() == 4096 {
            times.pop_front();
        }
        times.push_back(t.elapsed().as_nanos());
        batches += 1;
    }
    if let Some(recorder) = recorder {
        let stats = recorder.finish()?;
        if stats.committed != scene.revision() {
            return Err("durable revision mismatch".into());
        }
        eprintln!("memory_stats={stats:?}");
    }
    let sample_count = times.len();
    times.make_contiguous().sort_unstable();
    let p95 = times
        .get(times.len().saturating_sub(1) * 95 / 100)
        .copied()
        .unwrap_or(0);
    println!(
        "batches={batches} patches={patches} deltas={deltas} live_nodes={} ring={} apply_p95_ns={p95} sample_count={sample_count}",
        scene.nodes().len(),
        scene.retained()
    );
    if fixture_pid.is_some() {
        println!(
            "fixture_window_positions={} fixture_button_seen={} fixture_delta_count={fixture_updates} fixture_button_transitions={fixture_button_transitions}",
            fixture_positions.len(),
            fixture_button
        );
        if fixture_positions.len() < 2
            || !fixture_button
            || fixture_updates < 2
            || fixture_button_transitions < 2
        {
            return Err("fixture contract failed".into());
        }
    }
    Ok(())
}
