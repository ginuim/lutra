//! Interactive CLI playground and latency benchmark for `lutra-core`.

use std::io::{self, BufRead, Write};
use std::time::Instant;

use lutra_core::engine::vk;
use lutra_core::LutraEngine;
use lutra_protocol::Modifiers;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench") {
        run_benchmark();
        return;
    }

    println!("=== 小水獭 Lutra IME (M1 离线引擎交互测试) ===");
    println!("输入拼音串回车查看候选；输入 `:bench` 运行延迟压测；输入 `:quit` 退出。\n");

    let mut engine = LutraEngine::new();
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
            run_benchmark();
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

fn run_benchmark() {
    let mut engine = LutraEngine::new();
    let samples = [
        "nihao",
        "xiaoshuita",
        "shenjingwangluo",
        "jinrongjigou",
        "womenxuyaoanquandeshurufa",
        "lixianyinsiziyanshurufa",
        "zhegexitongxingnenghenhao",
        "jintiandegongzuowanchengle",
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

    println!("=== Lutra M1 逐键延迟压测 ({n} 次按键，含纯 Rust GRU 神经重排) ===");
    println!("  P50 : {:.3} ms ({p50} µs)", p50 as f64 / 1000.0);
    println!("  P95 : {:.3} ms ({p95} µs)", p95 as f64 / 1000.0);
    println!("  P99 : {:.3} ms ({p99} µs)", p99 as f64 / 1000.0);
    println!("  MAX : {:.3} ms ({max} µs)", max as f64 / 1000.0);
}
