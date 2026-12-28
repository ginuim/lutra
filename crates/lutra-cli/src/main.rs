//! Interactive CLI playground and latency benchmark for `lutra-core`.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use lutra_core::engine::vk;
use lutra_core::LutraEngine;
use lutra_protocol::Modifiers;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bench_mode = args.iter().any(|a| a == "--bench");
    let explicit_dict = args
        .windows(2)
        .find(|w| w[0] == "--dict")
        .map(|w| PathBuf::from(&w[1]));

    let mut engine = load_engine(explicit_dict.as_deref());

    if bench_mode {
        run_benchmark(&mut engine);
        return;
    }

    println!(
        "=== 小水獭 Lutra IME (离线词库: {} 条) ===",
        engine.dict_entry_count()
    );
    println!("输入拼音串回车查看候选；输入 `:bench` 运行延迟压测；输入 `:quit` 退出。\n");

    let stdin = io::stdin();
    let mut stdout = io::stdout();

    loop {
        print!("lutra> ");
        let _ = stdout.flush();

        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let input = line.trim();
        if input.is_empty() {
            continue;
        }
        if input == ":quit" || input == ":q" {
            break;
        }
        if input == ":bench" {
            run_benchmark(&mut engine);
            continue;
        }

        let start = Instant::now();
        let cands = engine.query(input);
        let elapsed_us = start.elapsed().as_micros();

        if cands.is_empty() {
            println!("  (无候选)  [{elapsed_us} µs]");
        } else {
            let top: Vec<String> = cands
                .iter()
                .take(5)
                .enumerate()
                .map(|(i, c)| format!("{}.{} ({:.2})", i + 1, c.text, c.score))
                .collect();
            println!("  {}  [{elapsed_us} µs]", top.join("  "));
        }
        engine.reset();
    }
}

fn load_engine(explicit: Option<&Path>) -> LutraEngine {
    let candidate_paths: Vec<PathBuf> = if let Some(p) = explicit {
        vec![p.to_path_buf()]
    } else {
        let mut paths = vec![PathBuf::from("data/lutra.ltrd")];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                paths.push(dir.join("lutra.ltrd"));
            }
        }
        paths
    };

    for path in candidate_paths {
        if path.exists() {
            let t0 = Instant::now();
            match LutraEngine::from_binary_dict(&path) {
                Ok(engine) => {
                    println!(
                        "Loaded binary lexicon {} ({} entries in {} ms)",
                        path.display(),
                        engine.dict_entry_count(),
                        t0.elapsed().as_millis()
                    );
                    return engine;
                }
                Err(err) => {
                    eprintln!("Warning: failed to load {}: {err}", path.display());
                }
            }
        }
    }

    LutraEngine::new()
}

fn run_benchmark(engine: &mut LutraEngine) {
    let samples = [
        "nihao",
        "xiaoshuita",
        "shenjingwangluo",
        "jinrongjigou",
        "womenxuyaoanquandeshurufa",
        "lixianyinsiziyanshurufa",
        "zhegexitongxingnenghenhao",
        "jintiandegongzuowanchengle",
        "rengongzhinengdamo",
        "zhongguoyinhang",
    ];

    let mut timings_us: Vec<u128> = Vec::with_capacity(samples.len() * 60);
    let mods = Modifiers::default();

    // Warmup
    for s in &samples {
        let _ = engine.query(s);
        engine.reset();
    }

    // Simulate realistic per-keystroke typing latency across 50 iterations.
    for _ in 0..50 {
        for sample in &samples {
            for ch in sample.chars() {
                let t0 = Instant::now();
                let _ = engine.process_key(0, Some(ch), mods);
                timings_us.push(t0.elapsed().as_micros());
            }
            let _ = engine.process_key(vk::SPACE, Some(' '), mods);
        }
    }

    timings_us.sort_unstable();
    let n = timings_us.len();
    let p50 = timings_us[n / 2];
    let p95 = timings_us[(n * 95) / 100];
    let p99 = timings_us[(n * 99) / 100];
    let max = timings_us[n - 1];

    println!(
        "=== Lutra 逐键延迟压测 ({n} 次按键，词库 {} 条，含纯 Rust GRU 神经重排) ===",
        engine.dict_entry_count()
    );
    println!("  P50 : {:.3} ms ({p50} µs)", p50 as f64 / 1000.0);
    println!("  P95 : {:.3} ms ({p95} µs)", p95 as f64 / 1000.0);
    println!("  P99 : {:.3} ms ({p99} µs)", p99 as f64 / 1000.0);
    println!("  MAX : {:.3} ms ({max} µs)", max as f64 / 1000.0);
}
