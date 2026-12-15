#![allow(clippy::expect_used)]

//! The IO rule for a pure Rust crate, as an integration test.
//! Copy to `tests/architecture_test.rs` of every pure crate; `cargo test` runs it
//! and fails on any IO import or IO call in `src/`. Edge crates and composition roots
//! do not get this file. Source: `.agents/skills/rust-architecture`.

use std::fs;
use std::path::{Path, PathBuf};

const FORBIDDEN_IMPORTS: &[(&str, &str)] = &[
    ("std::fs", "file IO belongs in an edge crate behind a trait"),
    (
        "std::net",
        "network IO belongs in an edge crate behind a trait",
    ),
    (
        "std::env",
        "read config in the composition root and pass Settings in",
    ),
    ("std::process", "process spawning belongs in an edge crate"),
    ("std::os::", "OS-specific APIs belong in an edge crate"),
    ("tokio", "async runtime / IO belongs in an edge crate"),
    (
        "reqwest",
        "HTTP client belongs in an edge crate behind a trait",
    ),
    (
        "libloading",
        "dynamic library loading belongs in an edge crate",
    ),
    (
        "ort",
        "ONNX Runtime belongs in an edge crate behind a trait",
    ),
];

const FORBIDDEN_CALLS: &[(&str, &str)] = &[
    (
        "SystemTime::now",
        "take wall time from an injected Clock trait",
    ),
    (
        "Instant::now",
        "take monotonic time from an injected Clock trait",
    ),
    (
        "thread::sleep",
        "waiting belongs in an edge crate; pass elapsed time in",
    ),
    (
        "println!",
        "log with `log` or `tracing`; stdout belongs in the composition root",
    ),
    (
        "eprintln!",
        "log with `log` or `tracing`; stderr belongs in the composition root",
    ),
    (
        "print!",
        "log with `log` or `tracing`; stdout belongs in the composition root",
    ),
    (
        "eprint!",
        "log with `log` or `tracing`; stderr belongs in the composition root",
    ),
    ("dbg!", "remove debug prints; use `log` or `tracing`"),
    (
        "unsafe {",
        "unsafe belongs in FFI / native edge crates, not pure core",
    ),
];

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn strip_line_comments(line: &str) -> &str {
    match line.find("//") {
        Some(idx) => &line[..idx],
        None => line,
    }
}

fn check_source(path: &str, source: &str) -> Vec<String> {
    let mut violations = Vec::new();
    let mut in_block_comment = false;
    let mut in_cfg_test = false;

    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        let mut line = raw_line;

        if in_block_comment {
            if let Some(end) = line.find("*/") {
                line = &line[end + 2..];
                in_block_comment = false;
            } else {
                continue;
            }
        }
        if let Some(start) = line.find("/*") {
            if let Some(end) = line[start + 2..].find("*/") {
                let _ = end;
                line = &line[..start];
            } else {
                line = &line[..start];
                in_block_comment = true;
            }
        }

        let code = strip_line_comments(line).trim();
        if code.is_empty() {
            continue;
        }
        if code.starts_with("#[cfg(test)]") {
            in_cfg_test = true;
            continue;
        }
        if in_cfg_test {
            continue;
        }

        for (pattern, instead) in FORBIDDEN_IMPORTS {
            let matched = if pattern.ends_with("::") {
                code.contains(pattern)
            } else {
                code.starts_with(&format!("use {pattern}::"))
                    || code.starts_with(&format!("use {pattern};"))
                    || code.starts_with(&format!("use {pattern} "))
                    || code.starts_with(&format!("use ::{pattern}::"))
                    || code.contains(&format!("{pattern}::"))
            };
            if matched {
                violations.push(format!("{path}:{line_no}: {pattern} -> {instead}"));
            }
        }

        for (pattern, instead) in FORBIDDEN_CALLS {
            if code.contains(pattern) {
                violations.push(format!("{path}:{line_no}: {pattern} -> {instead}"));
            }
        }
    }

    violations
}

#[test]
fn src_has_no_io_imports_or_calls() {
    let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files);
    assert!(
        !files.is_empty(),
        "expected .rs files in {}",
        src_dir.display()
    );

    let mut all_violations = Vec::new();
    for file in files {
        let content = fs::read_to_string(&file).expect("read source file");
        let display = file.display().to_string();
        all_violations.extend(check_source(&display, &content));
    }

    assert!(
        all_violations.is_empty(),
        "Pure crate architecture violations:\n{}",
        all_violations.join("\n")
    );
}
