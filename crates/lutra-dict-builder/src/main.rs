//! Offline dictionary compiler for Lutra IME (小水獭).
//!
//! Converts one or more Rime `.dict.yaml` files (e.g., `rime-ice` 雾凇拼音) and/or
//! custom TSV files into a single fast-loading binary `.ltrd` lexicon.

use std::path::PathBuf;
use std::time::Instant;

use lutra_core::Dictionary;

struct InputSpec {
    kind: InputKind,
    path: PathBuf,
    weight: f32,
}

enum InputKind {
    RimeYaml,
    Tsv,
}

fn print_usage() {
    eprintln!(
        "Usage: lutra-dict-builder --output <out.ltrd> [options]\n\
         \n\
         Options:\n\
           --output <path>       Output binary .ltrd file path (required)\n\
           --rime <path>         Add a Rime .dict.yaml file (repeatable)\n\
           --tsv <path>          Add a TSV file `pinyin<TAB>word<TAB>freq` (repeatable)\n\
           --weight <f32>        Weight multiplier for the NEXT --rime/--tsv input (default 1.0)\n\
           --min-freq <f32>      Minimum frequency threshold for Rime YAML entries (default 0)\n\
           --include-builtin     Also merge Lutra's built-in starter dictionary\n"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_usage();
        return;
    }

    let mut output: Option<PathBuf> = None;
    let mut min_freq: f32 = 0.0;
    let mut next_weight: f32 = 1.0;
    let mut include_builtin = false;
    let mut inputs: Vec<InputSpec> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--output" | "-o" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    output = Some(PathBuf::from(p));
                }
            }
            "--min-freq" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    min_freq = v.parse().expect("invalid --min-freq float");
                }
            }
            "--weight" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    next_weight = v.parse().expect("invalid --weight float");
                }
            }
            "--rime" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    inputs.push(InputSpec {
                        kind: InputKind::RimeYaml,
                        path: PathBuf::from(p),
                        weight: next_weight,
                    });
                    next_weight = 1.0;
                }
            }
            "--tsv" => {
                i += 1;
                if let Some(p) = args.get(i) {
                    inputs.push(InputSpec {
                        kind: InputKind::Tsv,
                        path: PathBuf::from(p),
                        weight: next_weight,
                    });
                    next_weight = 1.0;
                }
            }
            "--include-builtin" => {
                include_builtin = true;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                print_usage();
                std::process::exit(1);
            }
        }
        i += 1;
    }

    let Some(output_path) = output else {
        eprintln!("Error: --output is required");
        print_usage();
        std::process::exit(1);
    };
    if inputs.is_empty() && !include_builtin {
        eprintln!("Error: provide at least one --rime or --tsv input");
        std::process::exit(1);
    }

    let t0 = Instant::now();
    let mut dict = if include_builtin {
        Dictionary::with_builtin()
    } else {
        Dictionary::default()
    };

    let mut total_parsed = 0usize;
    for spec in &inputs {
        let count = match spec.kind {
            InputKind::RimeYaml => dict
                .load_rime_yaml_file(&spec.path, spec.weight, min_freq)
                .unwrap_or_else(|e| {
                    eprintln!("Failed to load Rime YAML {}: {e}", spec.path.display());
                    std::process::exit(1);
                }),
            InputKind::Tsv => {
                let content = std::fs::read_to_string(&spec.path).unwrap_or_else(|e| {
                    eprintln!("Failed to load TSV {}: {e}", spec.path.display());
                    std::process::exit(1);
                });
                dict.load_tsv_str(&content, spec.weight)
            }
        };
        println!(
            "  + Loaded {:>7} entries from {} (weight={})",
            count,
            spec.path.display(),
            spec.weight
        );
        total_parsed += count;
    }

    dict.finalize();
    dict.save_binary_file(&output_path).unwrap_or_else(|e| {
        eprintln!("Failed to write {}: {e}", output_path.display());
        std::process::exit(1);
    });

    let size_bytes = std::fs::metadata(&output_path)
        .map(|m| m.len())
        .unwrap_or(0);
    let build_ms = t0.elapsed().as_millis();

    // Verify binary load speed immediately.
    let t_load = Instant::now();
    let reloaded = Dictionary::load_binary_file(&output_path).expect("verify reload failed");
    let load_ms = t_load.elapsed().as_millis();

    println!("=== Lutra Dictionary Built ===");
    println!("  Output     : {}", output_path.display());
    println!("  Parsed     : {total_parsed} raw entries");
    println!(
        "  Finalized  : {} entries across {} unique pinyin keys",
        reloaded.entry_count(),
        reloaded.unique_key_count()
    );
    println!("  File size  : {:.2} MB", size_bytes as f64 / (1024.0 * 1024.0));
    println!("  Build time : {build_ms} ms");
    println!("  Load time  : {load_ms} ms");
}
