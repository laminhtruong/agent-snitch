//! Giai đoạn 0: kiểm chứng giọng Supertonic 3 từ Rust.
//! Chạy: `cargo run --release -- [--play] [--out speech.wav]`

use std::collections::HashMap;
use std::num::NonZero;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsSupertonicModelConfig,
};

const DEMO: &str =
    "Ta đa! Tắc Kè lên sóng. Claude đọc ba tệp rồi chuyển sang chạy kiểm thử. Nín thở nào!";

fn model_folder() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    base.join("AgentSnitch").join("supertonic-3-int8")
}

fn memory() -> String {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    counters.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    let mib = |bytes: usize| bytes / (1024 * 1024);
    format!(
        "WS={} MiB, peak WS={} MiB, private={} MiB",
        mib(counters.WorkingSetSize),
        mib(counters.PeakWorkingSetSize),
        mib(counters.PagefileUsage)
    )
}

/// Trả các trang nhớ không dùng về cho Windows sau khi gỡ model.
fn trim() {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}

fn load(folder: &PathBuf) -> OfflineTts {
    let file = |name: &str| Some(folder.join(name).to_string_lossy().into_owned());
    let config = OfflineTtsConfig {
        model: OfflineTtsModelConfig {
            supertonic: OfflineTtsSupertonicModelConfig {
                duration_predictor: file("duration_predictor.int8.onnx"),
                text_encoder: file("text_encoder.int8.onnx"),
                vector_estimator: file("vector_estimator.int8.onnx"),
                vocoder: file("vocoder.int8.onnx"),
                tts_json: file("tts.json"),
                unicode_indexer: file("unicode_indexer.bin"),
                voice_style: file("voice.bin"),
            },
            num_threads: 2,
            provider: Some("cpu".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    OfflineTts::create(&config).expect("không nạp được model Supertonic")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let play = args.iter().any(|a| a == "--play");
    let out = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1));
    let folder = model_folder();

    println!("khởi động          {}", memory());
    let started = Instant::now();
    let tts = load(&folder);
    println!("nạp model {:.2}s     {}", started.elapsed().as_secs_f32(), memory());

    let config = GenerationConfig {
        sid: 1,
        speed: 1.08,
        num_steps: 6,
        extra: Some(HashMap::from([("lang".to_string(), serde_json::json!("vi"))])),
        ..Default::default()
    };

    let mut last = None;
    for _ in 0..3 {
        let started = Instant::now();
        let audio = tts
            .generate_with_config(DEMO, &config, None::<fn(&[f32], f32) -> bool>)
            .expect("không tạo được audio");
        let spent = started.elapsed().as_secs_f32();
        let seconds = audio.samples().len() as f32 / audio.sample_rate() as f32;
        println!(
            "đọc {spent:.2}s cho {seconds:.2}s audio (RTF {:.2})  {}",
            spent / seconds,
            memory()
        );
        last = Some((audio.samples().to_vec(), audio.sample_rate()));
    }
    let (samples, rate) = last.unwrap();
    if let Some(path) = out {
        sherpa_onnx::write(path, &samples, rate);
    }

    drop(tts);
    println!("gỡ model           {}", memory());
    trim();
    println!("trả RAM cho Windows {}", memory());
    let started = Instant::now();
    let tts = load(&folder);
    println!("nạp lại {:.2}s       {}", started.elapsed().as_secs_f32(), memory());
    drop(tts);

    if play {
        let sink = rodio::DeviceSinkBuilder::open_default_sink().expect("không mở được loa");
        let seconds = samples.len() as f32 / rate as f32;
        let buffer = rodio::buffer::SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(rate as u32).unwrap(),
            samples,
        );
        sink.mixer().add(buffer);
        println!("đang phát          {}", memory());
        std::thread::sleep(Duration::from_secs_f32(seconds + 0.3));
    }
}
