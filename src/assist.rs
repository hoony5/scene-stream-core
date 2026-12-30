//! FS-55: bounded one-shot text/WAV ingress into the existing Rust runtime.
use serde_json::json;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const MAX_TEXT: usize = 4096;
const ASR_TIMEOUT: Duration = Duration::from_secs(90);
type Result<T> = std::result::Result<T, String>;

fn text_input(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.len() > MAX_TEXT || s.contains('\0') {
        return Err("utterance bound".into());
    }
    Ok(s)
}

// Validate only uncompressed, bounded PCM; permit ordinary RIFF metadata chunks.
// Return duration and exact constant-PCM silence; never guess from amplitude.
fn pcm_data(wav: &[u8], rate: usize) -> Result<&[u8]> {
    if wav.len() < 12 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("RIFF/WAVE required".into());
    }
    let u32le = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap()) as usize;
    let u16le = |s: &[u8]| u16::from_le_bytes(s.try_into().unwrap());
    if u32le(&wav[4..8]).checked_add(8) != Some(wav.len()) {
        return Err("RIFF size mismatch".into());
    }
    let mut p = 12;
    let mut fmt = false;
    let mut data = None;
    while p < wav.len() {
        let header = wav.get(p..p + 8).ok_or("truncated chunk")?;
        let n = u32le(&header[4..8]);
        let end = p
            .checked_add(8)
            .and_then(|x| x.checked_add(n))
            .ok_or("chunk size")?;
        let body = wav.get(p + 8..end).ok_or("truncated chunk")?;
        match &header[..4] {
            b"fmt " if !fmt && body.len() >= 16 => {
                fmt = u16le(&body[..2]) == 1
                    && u16le(&body[2..4]) == 1
                    && u32le(&body[4..8]) == rate
                    && u32le(&body[8..12]) == rate * 2
                    && u16le(&body[12..14]) == 2
                    && u16le(&body[14..16]) == 16;
                if !fmt {
                    return Err("expected bounded mono PCM16 at required sample rate".into());
                }
            }
            b"fmt " => return Err("invalid/duplicate format".into()),
            b"data" if data.is_none() && fmt => data = Some(body),
            b"data" => return Err("invalid/duplicate data".into()),
            _ => {}
        }
        p = end.checked_add(n % 2).ok_or("chunk alignment")?;
        if p > wav.len() {
            return Err("truncated padding".into());
        }
    }
    let data = data.ok_or("missing PCM")?;
    if data.is_empty() || data.len() > rate * 20 || data.len() % 2 != 0 {
        return Err("PCM duration/size bound".into());
    }
    Ok(data)
}

fn pcm(wav: &[u8], rate: usize) -> Result<(usize, bool)> {
    let data = pcm_data(wav, rate)?;
    Ok((
        data.len() / (rate / 500),
        data.as_chunks::<2>().0.iter().all(|s| s == &data[..2]),
    ))
}

// FS-60: remove only exact digital zero runs >=1s, retaining 250ms on each
// side. The original sample-index ranges are the complete inverse timing map.
fn compact_zero(wav: Vec<u8>) -> Result<(Vec<u8>, Vec<[usize; 2]>)> {
    let data = pcm_data(&wav, 16000)?;
    let mut ranges = Vec::new();
    let mut start = None;
    for (i, sample) in data
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .map(|(i, s)| (i, *s))
        .chain(std::iter::once((data.len() / 2, [1, 0])))
    {
        if sample == [0, 0] {
            start.get_or_insert(i);
        } else if let Some(lo) = start.take()
            && i - lo >= 16000
        {
            ranges.push([lo + 4000, i - 4000]);
        }
    }
    if ranges.is_empty() {
        return Ok((wav, ranges));
    }
    let removed: usize = ranges.iter().map(|r| r[1] - r[0]).sum();
    let size = data.len() - 2 * removed;
    let mut out = Vec::with_capacity(44 + size);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16000u32.to_le_bytes());
    out.extend_from_slice(&32000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    let mut pos = 0;
    for [lo, hi] in &ranges {
        out.extend_from_slice(&data[pos..2 * lo]);
        pos = 2 * hi;
    }
    out.extend_from_slice(&data[pos..]);
    Ok((out, ranges))
}

fn wav_bytes(p: &Path, rate: usize) -> Result<Vec<u8>> {
    let max_pcm = rate * 20;
    let f = fs::File::open(p).map_err(|e| e.to_string())?;
    if !f.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("regular WAV required".into());
    }
    let mut out = Vec::new();
    f.take((max_pcm + 65537) as u64)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    if out.len() > max_pcm + 65536 {
        return Err("WAV file bound".into());
    }
    Ok(out)
}

fn read_wav(p: &Path, rate: usize) -> Result<(usize, bool)> {
    pcm(&wav_bytes(p, rate)?, rate)
}

fn local_path(s: &str) -> Result<std::path::PathBuf> {
    let p = Path::new(s);
    if !p.is_absolute() {
        return Err("explicit absolute local path required".into());
    }
    let p = p.canonicalize().map_err(|e| e.to_string())?;
    if !p.is_file() {
        return Err("local file required".into());
    }
    Ok(p)
}

// This is an explicitly configured speech adapter, not a model-selected tool.
fn asr_output(
    command: &mut Command,
    limit: usize,
    timeout: Duration,
    input: Option<Vec<u8>>,
) -> Result<String> {
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let writer = input.map(|bytes| {
        let mut pipe = child.stdin.take().expect("piped stdin");
        let (tx, rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let _ = tx.send(pipe.write_all(&bytes));
        });
        rx
    });
    let pipe = child.stdout.take().ok_or("ASR stdout")?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut out = Vec::new();
        let r = pipe
            .take((limit + 1) as u64)
            .read_to_end(&mut out)
            .map(|_| out);
        let _ = tx.send(r);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("ASR timeout/wait failure; no retry".into());
            }
        }
    };
    if let Some(writer) = writer {
        writer
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| "ASR input timeout")?
            .map_err(|e| e.to_string())?;
    }
    let out = rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|_| "ASR output timeout")?
        .map_err(|e| e.to_string())?;
    if !status.success() || out.len() > limit {
        return Err("ASR failed or oversized result".into());
    }
    String::from_utf8(out).map_err(|_| "ASR output is not UTF-8".into())
}

fn transcribe(whisper: &Path, model: &Path, wav: &Path, lang: &str) -> Result<String> {
    let text = asr_output(
        Command::new(whisper)
            .arg("-m")
            .arg(model)
            .arg("-f")
            .arg(wav)
            .args(["-l", lang, "-t", "4", "-nt", "-np"]),
        MAX_TEXT,
        ASR_TIMEOUT,
        None,
    )?;
    Ok(text_input(&text)?.to_string())
}

fn audio_cpp_transcribe(worker: &Path, model: &Path, wav: &[u8], lang: &str) -> Result<String> {
    let pcm = pcm_data(wav, 16000)?.to_vec();
    let text = asr_output(
        Command::new(worker).arg("asr").arg(model).arg(lang),
        MAX_TEXT,
        ASR_TIMEOUT,
        Some(pcm),
    )?;
    Ok(text_input(&text)?.to_string())
}

fn audio_cpp_input(
    wav: &str,
    worker: Option<&str>,
    model: &str,
    lang: &str,
) -> Result<(String, &'static str, Option<usize>)> {
    let bytes = wav_bytes(&local_path(wav)?, 16000)?;
    let (duration, silent) = pcm(&bytes, 16000)?;
    let text = if silent {
        String::new()
    } else {
        let worker = match worker {
            Some(path) => local_path(path)?,
            None => std::env::current_exe()
                .map_err(|e| e.to_string())?
                .parent()
                .ok_or("missing executable directory")?
                .join("audio")
                .join("libs")
                .join("scene-audio-win.exe")
                .canonicalize()
                .map_err(|e| e.to_string())?,
        };
        audio_cpp_transcribe(&worker, &local_path(model)?, &bytes, lang)?
    };
    Ok((text, "local_audio_cpp", Some(duration)))
}

fn apple_text(output: &str) -> Result<String> {
    let value: serde_json::Value =
        serde_json::from_str(output).map_err(|_| "invalid Apple ASR response")?;
    let text = value
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or("missing Apple ASR text")?;
    let text = text_input(text)?;
    if text.is_empty() || text.chars().any(char::is_control) {
        return Err("invalid Apple ASR text".into());
    }
    Ok(text.to_string())
}

fn apple_transcribe(binary: &Path, wav: &Path, lang: &str) -> Result<String> {
    let output = asr_output(
        Command::new(binary).arg(lang).arg(wav),
        MAX_TEXT * 6 + 128,
        Duration::from_secs(15),
        None,
    )?;
    apple_text(&output)
}

// Explicit caller-owned whisper-server; never discover or start a listener.
fn resident_transcribe(curl: &Path, port: u16, bytes: Vec<u8>, lang: &str) -> Result<String> {
    let url = format!("http://127.0.0.1:{port}/inference");
    let output = asr_output(
        Command::new(curl).args([
            "-q",
            "--silent",
            "--show-error",
            "--fail",
            "--noproxy",
            "*",
            "--proto",
            "=http",
            "--connect-timeout",
            "2",
            "--max-time",
            "15",
            "--form",
            "file=@-;filename=input.wav;type=audio/wav",
            "--form",
            "response_format=json",
            "--form",
            &format!("language={lang}"),
            &url,
        ]),
        MAX_TEXT * 6 + 128,
        Duration::from_secs(16),
        Some(bytes),
    )?;
    apple_text(&output)
}

fn narration(result: &serde_json::Value) -> Option<String> {
    match result["state"].as_str()? {
        "no_speech" => None,
        "verified" => {
            if result["detail"]["execution"] == "fixed_scope_adapter"
                && let Some(n) = result["detail"]["status"]["counts"]["done"].as_u64()
                && let Some(b) = result["detail"]["status"]["counts"]["blocked"].as_u64()
            {
                return Some(format!(
                    "작업 {n}개를 검증 완료했습니다. 조건에 따라 {b}개는 실행하지 않았습니다."
                ));
            }
            let detail = result["detail"].as_object();
            if let Some(d) = detail
                && d.len() == 3
                && d.get("revision").is_some_and(|v| v.is_u64())
                && d.get("retained").is_some_and(|v| v.is_u64())
                && let Some(n) = d.get("nodes").and_then(|v| v.as_u64())
            {
                return Some(format!("현재 화면에서 객체 {n}개를 확인했습니다."));
            }
            if let Some(n) = result["detail"]["objects"].as_array().map(Vec::len)
                && let Some(total) = result["detail"]["total"].as_u64()
            {
                return Some(format!("화면 객체 {total}개 중 {n}개를 조회했습니다."));
            }
            if let Some(n) = result["detail"]["steps"].as_array().map(Vec::len) {
                return Some(format!("조회 {n}건을 완료했습니다."));
            }
            if let Some(n) = result["detail"]["events"].as_array().map(Vec::len) {
                return Some(format!("변경 기록 {n}건을 조회했습니다."));
            }
            Some("요청을 완료했습니다.".into())
        }
        _ => Some("명령을 확인할 수 없습니다.".into()),
    }
}

pub fn cli(args: &[String]) -> Result<()> {
    let split = args.iter().position(|s| s == "--").ok_or(
        "assist --text TEXT | --wav ABS --whisper ABS --model ABS --lang ko|en [--apple ABS] | --wav ABS [--audio-cpp ABS] --model ABS --lang ko|en (Windows) | --wav ABS --resident-curl ABS --port PORT --lang ko|en [--compact-silence] [--status-bank ABS] [--tts-request] -- CONFIG [runtime options]",
    )?;
    let (input, runtime) = (&args[..split], &args[split + 1..]);
    if runtime.is_empty() {
        return Err("runtime config required".into());
    }
    // One-shot speech never enables autonomous triggers.
    if runtime
        .iter()
        .any(|s| matches!(s.as_str(), "--enable-triggers" | "--enable-trigger-writes"))
    {
        return Err("assist does not enable autonomous triggers".into());
    }
    let start = Instant::now();
    let (input, tts_request) = if let [rest @ .., flag] = input
        && flag == "--tts-request"
    {
        (rest, true)
    } else {
        (input, false)
    };
    let (input, status_bank) = if let [rest @ .., flag, path] = input
        && flag == "--status-bank"
    {
        let p = Path::new(path);
        if !p.is_absolute() {
            return Err("absolute status bank required".into());
        }
        let p = p.canonicalize().map_err(|e| e.to_string())?;
        if !p.is_dir() {
            return Err("status bank directory required".into());
        }
        (rest, Some(p))
    } else {
        (input, None)
    };
    let (input, apple) = if let [rest @ .., flag, path] = input
        && flag == "--apple"
    {
        if !cfg!(target_os = "macos") || rest.first().is_none_or(|s| s != "--wav") {
            return Err("Apple ASR requires macOS WAV input".into());
        }
        (rest, Some(local_path(path)?))
    } else {
        (input, None)
    };
    let (input, compact) = if let [rest @ .., flag] = input
        && flag == "--compact-silence"
    {
        if !rest.iter().any(|s| s == "--resident-curl") || apple.is_some() {
            return Err("silence compaction requires resident WAV ingress".into());
        }
        (rest, true)
    } else {
        (input, false)
    };
    let mut removed = Vec::new();
    let (text, backend, duration) = match input {
        [flag, text] if flag == "--text" => (text_input(text)?.to_string(), "text", None),
        [f, wav, m, model, l, lang]
            if cfg!(windows)
                && f == "--wav"
                && m == "--model"
                && l == "--lang"
                && matches!(lang.as_str(), "ko" | "en") =>
        {
            audio_cpp_input(wav, None, model, lang)?
        }
        [f, wav, w, worker, m, model, l, lang]
            if cfg!(windows)
                && f == "--wav"
                && w == "--audio-cpp"
                && m == "--model"
                && l == "--lang"
                && matches!(lang.as_str(), "ko" | "en") =>
        {
            audio_cpp_input(wav, Some(worker), model, lang)?
        }
        [f, wav, w, whisper, m, model, l, lang]
            if f == "--wav"
                && w == "--whisper"
                && m == "--model"
                && l == "--lang"
                && matches!(lang.as_str(), "ko" | "en") =>
        {
            let wav = local_path(wav)?;
            let (duration, silent) = read_wav(&wav, 16000)?;
            let (text, backend) = if silent {
                (
                    String::new(),
                    if apple.is_some() {
                        "apple_speech"
                    } else {
                        "local_whisper_cli"
                    },
                )
            } else if let Some(apple) = apple {
                match apple_transcribe(&apple, &wav, lang) {
                    Ok(text) => (text, "apple_speech"),
                    Err(_) => (
                        transcribe(&local_path(whisper)?, &local_path(model)?, &wav, lang)?,
                        "local_whisper_fallback",
                    ),
                }
            } else {
                (
                    transcribe(&local_path(whisper)?, &local_path(model)?, &wav, lang)?,
                    "local_whisper_cli",
                )
            };
            (text, backend, Some(duration))
        }
        [f, wav, c, curl, p, port, l, lang]
            if f == "--wav"
                && c == "--resident-curl"
                && p == "--port"
                && l == "--lang"
                && matches!(lang.as_str(), "ko" | "en")
                && apple.is_none() =>
        {
            let port = port
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or("invalid local port")?;
            let bytes = wav_bytes(&local_path(wav)?, 16000)?;
            let (duration, silent) = pcm(&bytes, 16000)?;
            let text = if silent {
                String::new()
            } else {
                let bytes = if compact {
                    let (b, r) = compact_zero(bytes)?;
                    removed = r;
                    b
                } else {
                    bytes
                };
                resident_transcribe(&local_path(curl)?, port, bytes, lang)?
            };
            (text, "local_whisper_resident", Some(duration))
        }
        _ => return Err("invalid assist input options".into()),
    };
    let (text, voice) = if duration.is_some() {
        match crate::mission::final_voice(&text) {
            crate::mission::VoiceFinal::Keep => (text, "final"),
            crate::mission::VoiceFinal::Corrected(s) => (s, "corrected"),
            crate::mission::VoiceFinal::Discard => (String::new(), "non_command"),
            crate::mission::VoiceFinal::Cancel { .. } => (String::new(), "cancelled"),
        }
    } else {
        (text, "text")
    };
    let removed_samples: usize = removed.iter().map(|r| r[1] - r[0]).sum();
    println!(
        "{}",
        json!({"event":"assist_input","backend":backend,"audio_ms":duration,
        "removed_samples":removed_samples,"removed_ranges":removed,"voice":voice,
        "input_ms":start.elapsed().as_secs_f64()*1000.0})
    );
    let request = if text.is_empty() {
        json!({"id":1,"state":"no_speech"})
    } else {
        json!({"id":1,"text":text})
    };
    let runtime_started = Instant::now();
    let result = crate::runtime::cli_once(runtime, request.to_string());
    println!(
        "{}",
        json!({"event":"assist_end","runtime_ms":runtime_started.elapsed().as_secs_f64()*1000.0,
        "session_closed":result.is_ok()})
    );
    let reply = result?;
    let outcome = reply.as_ref().and_then(|v| v["state"].as_str());
    if tts_request && let Some(text) = reply.as_ref().and_then(narration) {
        println!(
            "{}",
            json!({"event":"assist_tts_request","state":outcome,"text":text})
        );
    }
    if let Some(bank) = status_bank
        && let Some(file) = status_file(outcome)
    {
        let audio = (|| -> Result<serde_json::Value> {
            let path = bank.join(file).canonicalize().map_err(|e| e.to_string())?;
            if !path.starts_with(&bank) {
                return Err("status bank escape".into());
            }
            let (audio_ms, silent) = read_wav(&path, 24000)?;
            if silent {
                return Err("silent status audio".into());
            }
            Ok(
                json!({"event":"assist_tts","backend":"status_bank","audio_ms":audio_ms,"path":path,"state":outcome}),
            )
        })();
        let event = audio.unwrap_or_else(|_| json!({"event":"assist_tts","backend":"status_bank","state":"unavailable","command_state":outcome}));
        println!("{event}");
    }
    Ok(())
}

fn status_file(outcome: Option<&str>) -> Option<&'static str> {
    match outcome {
        Some("verified") => Some("verified.wav"),
        Some("no_speech") | None => None,
        Some(_) => Some("unverified.wav"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wav(samples: &[i16]) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&(36 + 2 * samples.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&16000u32.to_le_bytes());
        b.extend_from_slice(&32000u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(2 * samples.len() as u32).to_le_bytes());
        for x in samples {
            b.extend_from_slice(&x.to_le_bytes());
        }
        b
    }
    #[test]
    fn apple_output_is_one_final_nonempty_json_record() {
        assert_eq!(
            apple_text(r#"{"text":"화면 상태 알려줘.","ms":2}"#).unwrap(),
            "화면 상태 알려줘."
        );
        assert!(apple_text(r#"{"text":""}"#).is_err());
        assert!(apple_text(r#"{"text":"a\nb"}"#).is_err());
        assert!(apple_text("{\"text\":\"x\"}\n{\"text\":\"y\"}").is_err());
        assert!(apple_text("unstructured").is_err());
    }
    #[test]
    fn narration_is_bounded_to_verified_detail() {
        assert_eq!(
            narration(&json!({"state":"verified","detail":{"nodes":9,"revision":1,"retained":9}}))
                .as_deref(),
            Some("현재 화면에서 객체 9개를 확인했습니다.")
        );
        assert_eq!(
            narration(&json!({"state":"missing","detail":{"nodes":9}})).as_deref(),
            Some("명령을 확인할 수 없습니다.")
        );
        assert_eq!(
            narration(&json!({"state":"verified","detail":{"nodes":9,"text":"bad","other":1}}))
                .as_deref(),
            Some("요청을 완료했습니다.")
        );
        assert_eq!(narration(&json!({"state":"no_speech"})), None);
    }
    #[test]
    fn status_audio_is_bound_to_outcome() {
        assert_eq!(status_file(Some("verified")), Some("verified.wav"));
        assert_eq!(status_file(Some("planned")), Some("unverified.wav"));
        assert_eq!(status_file(Some("missing")), Some("unverified.wav"));
        assert_eq!(status_file(Some("no_speech")), None);
        assert_eq!(status_file(None), None);
    }
    #[test]
    fn exact_zero_compaction_preserves_nonzero_and_map() {
        let mut a = vec![17; 320];
        a.extend(vec![0; 32000]);
        a.extend(vec![-1; 320]);
        a.extend(vec![0; 15999]);
        let (b, ranges) = compact_zero(wav(&a)).unwrap();
        assert_eq!(ranges, vec![[4320, 28320]]);
        let expected = [&a[..4320], &a[28320..]].concat();
        assert_eq!(b, wav(&expected));
        let original = wav(&[1, 0, -1]);
        assert_eq!(compact_zero(original.clone()).unwrap(), (original, vec![]));
    }
    #[test]
    fn exact_pcm_and_silence() {
        assert_eq!(pcm(&wav(&[7; 320]), 16000).unwrap(), (20, true));
        assert_eq!(pcm(&wav(&[0, 1, 0, -1]), 16000).unwrap(), (0, false));
        assert!(pcm(&wav(&[]), 16000).is_err());
        assert!(pcm(&wav(&[0; 160001]), 16000).is_err());
        let mut bad = wav(&[0; 320]);
        bad[22] = 2;
        assert!(pcm(&bad, 16000).is_err());
        assert!(pcm(&bad[..bad.len() - 1], 16000).is_err());
        assert!(text_input(&"x".repeat(MAX_TEXT + 1)).is_err());
        assert!(text_input("a\0b").is_err());
    }
}
